mod inventario;
mod observacion;
mod operador;

pub(super) use inventario::exportar_lectura;

use std::collections::VecDeque;
use std::ffi::c_void;
use std::io;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;
use windows_sys::Win32::Foundation::{
    ERROR_CALL_NOT_IMPLEMENTED, ERROR_SERVICE_SPECIFIC_ERROR, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SERVICE_ACCEPT_PRESHUTDOWN, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_PRESHUTDOWN, SERVICE_CONTROL_STOP,
    SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE,
    SERVICE_STOP_PENDING, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    SetServiceStatus, StartServiceCtrlDispatcherW,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::WaitForSingleObject;

use super::consola::{confirmar_dato_equipo, pedir_codigo};
use super::infraestructura::api::{Api, ErrorApi, revisar, wide};
use super::infraestructura::ipc::{self, Contexto, NOMBRE_SERVICIO};
use super::infraestructura::persistencia::{
    Cola, Configuracion, guardar_secreto, leer_secreto, reemplazar, ruta_datos,
};
use super::infraestructura::recursos::Handle;
use super::protocolo::{
    Equipo, EstadoLectura, Evento, Instalacion, Inventario, TipoEvento, ahora_ms, fecha_iso,
};
use observacion::{Captura, SuscripcionPnp};
use operador::ServicioConsola;

const CONFIGURACION: &str = "instalacion.bin";
const REFRESCO_SENAL: Duration = Duration::from_secs(5);
const ESPERA_MINIMA_REINTENTO: Duration = Duration::from_secs(1);
const ESPERA_MAXIMA_REINTENTO: Duration = Duration::from_secs(30);
const MAX_RECIENTES: usize = 24;
const APAGADO: u8 = 2;

static CONTROL: OnceLock<Control> = OnceLock::new();

struct Control {
    emisor: SyncSender<Captura>,
    motivo: AtomicU8,
}

impl Control {
    fn preparar() -> io::Result<Receiver<Captura>> {
        let (emisor, receptor) = mpsc::sync_channel(128);
        CONTROL
            .set(Self {
                emisor,
                motivo: AtomicU8::new(0),
            })
            .map_err(|_| {
                io::Error::new(io::ErrorKind::AlreadyExists, "El servicio ya fue iniciado.")
            })?;
        Ok(receptor)
    }

    fn terminar(&self, motivo: u8) {
        let _ = self
            .motivo
            .compare_exchange(0, motivo, Ordering::AcqRel, Ordering::Acquire);
        let _ = self.emisor.try_send(Captura::Detener);
    }
}

pub fn aprovisionar(origen: &str, compartido: bool) -> io::Result<()> {
    let ruta = ruta_datos()?;
    if !ruta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Crea la instalacion con scripts/instalar.ps1.",
        ));
    }
    aprovisionar_en(origen, compartido, &ruta)
}

pub fn aprovisionar_en(origen: &str, compartido: bool, ruta: &Path) -> io::Result<()> {
    let api = Api::abrir(origen)?;
    let detectado = inventario::datos_equipo_instalacion();
    println!("\nAlta de una PC nueva");
    println!(
        "Este es el codigo de alta de PC, de un solo uso y distinto del codigo de la consola CLI."
    );
    println!(
        "El agente consulto por WMI la serie, el fabricante y el modelo. Confirma o corrige los valores antes de enviarlos."
    );
    let numero_serie = confirmar_dato_equipo("Numero de serie", detectado.numero_serie, 80)?;
    let marca = confirmar_dato_equipo("Marca", detectado.marca, 60)?;
    let modelo = confirmar_dato_equipo("Modelo", detectado.modelo, 80)?;
    let codigo = pedir_codigo("Codigo de alta de PC (Ctrl+V para pegar, luego Enter): ")?;
    let vinculada: Instalacion = api
        .enviar(
            "instalacion",
            None,
            json!({
                "codigo": codigo,
                "numeroSerie": numero_serie,
                "marca": marca,
                "modelo": modelo
            }),
        )
        .map_err(io::Error::other)?;
    let equipo = vinculada.equipo.codigo_qr.clone();
    let configuracion = Configuracion {
        origen: origen.to_owned(),
        instalacion_id: vinculada.instalacion_id,
        token: vinculada.token,
        perfil_compartido: compartido,
        equipo: vinculada.equipo,
    };
    guardar_secreto(&ruta.join(CONFIGURACION), &configuracion, true)?;
    println!("\nAlta completada: TrazaLab asigno el codigo QR {equipo}.");
    println!("El servicio empezara a enviar observaciones de esta PC.");
    Ok(())
}

pub fn despachar() -> io::Result<()> {
    let mut nombre = wide(NOMBRE_SERVICIO);
    let servicios = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: nombre.as_mut_ptr(),
            lpServiceProc: Some(entrada_servicio),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // La tabla permanece valida durante todo el dispatcher del SCM.
    revisar(unsafe { StartServiceCtrlDispatcherW(servicios.as_ptr()) })
}

unsafe extern "system" fn entrada_servicio(_: u32, _: *mut *mut u16) {
    let Ok(receptor) = Control::preparar() else {
        return;
    };
    let nombre = wide(NOMBRE_SERVICIO);
    let estado = unsafe {
        RegisterServiceCtrlHandlerExW(nombre.as_ptr(), Some(control_servicio), null_mut())
    };
    if estado.is_null() {
        return;
    }
    informar(estado, SERVICE_START_PENDING, 0);
    let resultado = ruta_datos().and_then(|ruta| {
        ejecutar(
            &ruta,
            Contexto::servicio(),
            receptor,
            || informar(estado, SERVICE_RUNNING, 0),
            || informar(estado, SERVICE_STOP_PENDING, 0),
        )
    });
    if let Err(error) = &resultado
        && let Ok(ruta) = ruta_datos()
    {
        let _ = reemplazar(&ruta.join("ultimo-error.log"), error.to_string().as_bytes());
    }
    informar(estado, SERVICE_STOPPED, u32::from(resultado.is_err()));
}

unsafe extern "system" fn control_servicio(
    control: u32,
    _: u32,
    _: *mut c_void,
    _: *mut c_void,
) -> u32 {
    let Some(estado) = CONTROL.get() else {
        return ERROR_CALL_NOT_IMPLEMENTED;
    };
    match control {
        SERVICE_CONTROL_PRESHUTDOWN => estado.terminar(APAGADO),
        SERVICE_CONTROL_STOP => estado.terminar(1),
        SERVICE_CONTROL_INTERROGATE => {}
        _ => return ERROR_CALL_NOT_IMPLEMENTED,
    }
    0
}

fn informar(handle: SERVICE_STATUS_HANDLE, estado: u32, error: u32) {
    let pendiente = matches!(estado, SERVICE_START_PENDING | SERVICE_STOP_PENDING);
    let estado = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: estado,
        dwControlsAccepted: if estado == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_PRESHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: if error == 0 {
            0
        } else {
            ERROR_SERVICE_SPECIFIC_ERROR
        },
        dwServiceSpecificExitCode: error,
        dwCheckPoint: u32::from(pendiente),
        dwWaitHint: if pendiente { 15_000 } else { 0 },
    };
    // SCM es el propietario del handle, que es valido hasta declarar STOPPED.
    unsafe { SetServiceStatus(handle, &estado) };
}

#[cfg(feature = "ensayo-local")]
pub fn ensayo(ruta: &Path) -> io::Result<()> {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    unsafe extern "system" fn interrumpir(_: u32) -> i32 {
        if let Some(control) = CONTROL.get() {
            control.terminar(1);
        }
        1
    }
    let receptor = Control::preparar()?;
    let contexto = Contexto::ensayo(ruta)?;
    revisar(unsafe { SetConsoleCtrlHandler(Some(interrumpir), 1) })?;
    let pid = ruta.join("ensayo.pid");
    reemplazar(&pid, std::process::id().to_string().as_bytes())?;
    let resultado = ejecutar(
        ruta,
        contexto,
        receptor,
        || println!("Servicio de ensayo activo."),
        || {},
    );
    let _ = std::fs::remove_file(pid);
    resultado
}

#[derive(Default)]
pub struct EstadoLocal {
    pub equipo: Equipo,
    pub inventario: Inventario,
    pub recientes: VecDeque<Evento>,
    pub pendientes: usize,
    pub descartados: u64,
    pub error_coleccion: Option<String>,
}

fn ejecutar(
    ruta: &Path,
    contexto: Contexto,
    receptor: Receiver<Captura>,
    disponible: impl FnOnce(),
    deteniendo: impl FnOnce(),
) -> io::Result<()> {
    let configuracion: Configuracion = leer_secreto(&ruta.join(CONFIGURACION))?;
    let configuracion = Arc::new(configuracion);
    let cola = Arc::new(Mutex::new(Cola::abrir(
        ruta.join(format!("eventos-{}", configuracion.instalacion_id)),
    )?));
    let ruta_marcador = ruta.join(format!("registro-{}.bin", configuracion.instalacion_id));
    let estado = Arc::new(Mutex::new(EstadoLocal {
        equipo: configuracion.equipo.clone(),
        ..EstadoLocal::default()
    }));
    let parada = Arc::new(Handle::evento()?);
    let terminar = Arc::new(AtomicBool::new(false));
    let cierre = Arc::new(Mutex::new(None::<Evento>));
    let perdidos = Arc::new(AtomicU64::new(0));
    let control = CONTROL
        .get()
        .expect("Se requiere preparar el control primero.");
    let (solicitar_inventario, inventarios) = mpsc::sync_channel(1);
    let (avisar, avisos) = mpsc::sync_channel(1);
    let pipe = ipc::preparar(&contexto)?;
    let ipc_config = configuracion.clone();
    let ipc_estado = estado.clone();
    let ipc_inventario = solicitar_inventario.clone();
    let ipc_parada = parada.clone();
    let consola = std::thread::Builder::new()
        .name("trazalab-consola".to_owned())
        .spawn(move || {
            if let Ok(mut consola) = ServicioConsola::abrir(ipc_config, ipc_estado, ipc_inventario)
            {
                let _ = ipc::servir(pipe, &ipc_parada, |solicitud| consola.atender(solicitud));
            }
        })?;
    let datos = Transporte {
        configuracion,
        cola: cola.clone(),
        estado: estado.clone(),
        cierre: cierre.clone(),
        terminar: terminar.clone(),
    };
    let transporte = std::thread::Builder::new()
        .name("trazalab-https".to_owned())
        .spawn(move || datos.ejecutar(avisos))?;
    vigilar_windows(control, &parada, ruta, &ruta_marcador, inventarios)?;
    let suscripciones = SuscripcionPnp::registrar(&control.emisor, &perdidos);
    if suscripciones.len() < 5 {
        bloqueo(&estado).error_coleccion =
            Some("Parte de las notificaciones Plug and Play no estan disponibles.".to_owned());
    }
    disponible();

    let ahora = ahora_ms();
    let inicio_windows = ahora.saturating_sub(unsafe { GetTickCount64() });
    let inicio = Evento::nuevo(
        TipoEvento::Inicio,
        "Servicio de Windows",
        ahora,
        json!({ "descripcion": "Servicio TrazaLab activo", "inicioWindowsUtc": fecha_iso(inicio_windows) }),
    );
    guardar_evento(&cola, &estado, inicio);
    let _ = avisar.try_send(());
    let _ = solicitar_inventario.try_send(());

    while control.motivo.load(Ordering::Acquire) == 0 {
        let Ok(captura) = receptor.recv_timeout(Duration::from_secs(5)) else {
            sumar_perdidos(&perdidos, &cola, &estado);
            continue;
        };
        sumar_perdidos(&perdidos, &cola, &estado);
        let evento = match captura {
            Captura::Detener => break,
            Captura::Pnp {
                agregado,
                tipo,
                referencia,
                fecha_ms,
            } => {
                let (clase, descripcion) = if agregado {
                    (
                        TipoEvento::PnpConectado,
                        "Interfaz de dispositivo detectada",
                    )
                } else {
                    (
                        TipoEvento::PnpDesconectado,
                        "Interfaz de dispositivo retirada",
                    )
                };
                let _ = solicitar_inventario.try_send(());
                Evento::nuevo(
                    clase,
                    "Windows Plug and Play",
                    fecha_ms,
                    json!({ "descripcion": descripcion, "tipoComponente": tipo, "dispositivoId": format!("{referencia:016x}") }),
                )
            }
            Captura::Registro { evento, marcador } => {
                if guardar_evento(&cola, &estado, evento) {
                    let datos: Vec<u8> = marcador
                        .iter()
                        .flat_map(|valor| valor.to_le_bytes())
                        .collect();
                    if reemplazar(&ruta_marcador, &datos).is_err() {
                        bloqueo(&estado).error_coleccion =
                            Some("No se pudo persistir el marcador de Windows.".to_owned());
                    }
                    let _ = avisar.try_send(());
                }
                continue;
            }
            Captura::ErrorRegistro => {
                bloqueo(&estado).error_coleccion = Some(
                    "El registro System de Windows no esta disponible. Se reintentara.".to_owned(),
                );
                continue;
            }
            Captura::Inventario(inventario) => {
                let mut actual = bloqueo(&estado);
                if actual.inventario == inventario
                    || (inventario.estado == EstadoLectura::NoDisponible
                        && actual.inventario.estado != EstadoLectura::NoDisponible)
                {
                    continue;
                }
                let datos = serde_json::to_value(&inventario).unwrap_or_default();
                actual.inventario = inventario;
                Evento::nuevo(
                    TipoEvento::Inventario,
                    "Windows WMI y EDID",
                    ahora_ms(),
                    datos,
                )
            }
        };
        guardar_evento(&cola, &estado, evento);
        let _ = avisar.try_send(());
    }

    deteniendo();
    if control.motivo.load(Ordering::Acquire) == APAGADO {
        let evento = Evento::nuevo(
            TipoEvento::Apagado,
            "Cierre de Windows",
            ahora_ms(),
            json!({ "descripcion": "Windows notifico que inicio el cierre o reinicio" }),
        );
        guardar_evento(&cola, &estado, evento.clone());
        *bloqueo(&cierre) = Some(evento);
    }
    terminar.store(true, Ordering::Release);
    let _ = avisar.try_send(());
    parada.activar();
    drop(receptor);
    drop(suscripciones);
    let _ = transporte.join();
    let _ = consola.join();
    Ok(())
}

fn vigilar_windows(
    control: &Control,
    parada: &Arc<Handle>,
    ruta: &Path,
    marcador: &Path,
    inventarios: Receiver<()>,
) -> io::Result<()> {
    let envios = control.emisor.clone();
    let ruta = ruta.to_owned();
    let fin_inventario = parada.clone();
    std::thread::Builder::new()
        .name("trazalab-inventario".to_owned())
        .spawn(move || {
            while inventarios.recv().is_ok() {
                // Agrupa cambios contiguos y evita consultar proveedores WMI por cada interfaz.
                std::thread::sleep(Duration::from_millis(400));
                let _ = inventarios.try_recv();
                if envios
                    .send(Captura::Inventario(
                        inventario::leer_separado(&ruta, &fin_inventario).unwrap_or_default(),
                    ))
                    .is_err()
                {
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        })?;
    let envios = control.emisor.clone();
    let parada = parada.clone();
    let marcador = marcador.to_owned();
    std::thread::Builder::new()
        .name("trazalab-windows".to_owned())
        .spawn(move || {
            while observacion::vigilar_registro(&envios, &parada, &marcador).is_err() {
                let _ = envios.try_send(Captura::ErrorRegistro);
                if unsafe { WaitForSingleObject(parada.raw(), 30_000) } != WAIT_TIMEOUT {
                    break;
                }
            }
        })?;
    Ok(())
}

pub fn bloqueo<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

fn guardar_evento(cola: &Mutex<Cola>, estado: &Mutex<EstadoLocal>, evento: Evento) -> bool {
    let (resultado, (pendientes, descartados)) = {
        let mut cola = bloqueo(cola);
        let resultado = cola.agregar(&evento);
        (resultado, cola.estado())
    };
    let mut estado = bloqueo(estado);
    estado.pendientes = pendientes;
    estado.descartados = descartados;
    if evento.tipo != TipoEvento::Inventario
        && !estado
            .recientes
            .iter()
            .any(|anterior| anterior.id == evento.id)
    {
        estado.recientes.push_front(evento);
        estado.recientes.truncate(MAX_RECIENTES);
    }
    if resultado.is_err() {
        estado.error_coleccion = Some("No se pudo guardar un evento en la cola.".to_owned());
    }
    resultado.is_ok()
}

fn sumar_perdidos(perdidos: &AtomicU64, cola: &Mutex<Cola>, estado: &Mutex<EstadoLocal>) {
    let cantidad = perdidos.swap(0, Ordering::Relaxed);
    if cantidad > 0 {
        let mut cola = bloqueo(cola);
        let _ = cola.anotar_descartes(cantidad);
        bloqueo(estado).descartados = cola.estado().1;
    }
}

struct Transporte {
    configuracion: Arc<Configuracion>,
    cola: Arc<Mutex<Cola>>,
    estado: Arc<Mutex<EstadoLocal>>,
    cierre: Arc<Mutex<Option<Evento>>>,
    terminar: Arc<AtomicBool>,
}

#[derive(Deserialize)]
struct Confirmacion {
    confirmados: Vec<Uuid>,
}

impl Transporte {
    fn ejecutar(self, avisos: Receiver<()>) {
        let Ok(api) = Api::abrir(&self.configuracion.origen) else {
            bloqueo(&self.estado).error_coleccion =
                Some("No se pudo abrir el cliente HTTPS.".to_owned());
            return;
        };
        let mut senal = Instant::now();
        let mut siguiente = senal;
        let mut espera = ESPERA_MINIMA_REINTENTO;
        loop {
            if self.terminar.load(Ordering::Acquire) {
                if let Some(evento) = bloqueo(&self.cierre).take() {
                    let _ = self.enviar(&api, &[evento]);
                }
                return;
            }
            let ahora = Instant::now();
            if ahora < siguiente {
                let _ = avisos.recv_timeout(siguiente - ahora);
                continue;
            }
            let hay_senal = ahora >= senal;
            if self.sincronizar(&api, hay_senal).is_ok() {
                if hay_senal {
                    senal = Instant::now() + REFRESCO_SENAL;
                }
                espera = ESPERA_MINIMA_REINTENTO;
                if bloqueo(&self.cola).estado().0 > 0 {
                    continue;
                }
                let _ = avisos.recv_timeout(senal.saturating_duration_since(Instant::now()));
            } else {
                siguiente = Instant::now() + espera;
                espera = (espera * 2).min(ESPERA_MAXIMA_REINTENTO);
            }
        }
    }

    fn sincronizar(&self, api: &Api, senal: bool) -> Result<(), ErrorApi> {
        let token = &self.configuracion.token;
        if senal {
            let equipo = api.enviar("senal", Some(token), json!({}))?;
            bloqueo(&self.estado).equipo = equipo;
        }
        let lote = bloqueo(&self.cola).lote(12)?;
        if !lote.is_empty() {
            self.enviar(api, &lote)?;
        }
        Ok(())
    }

    fn enviar(&self, api: &Api, eventos: &[Evento]) -> Result<(), ErrorApi> {
        let confirmacion: Confirmacion = api.enviar(
            "eventos",
            Some(&self.configuracion.token),
            json!({ "eventos": eventos }),
        )?;
        let confirmados: Vec<Uuid> = confirmacion
            .confirmados
            .into_iter()
            .filter(|id| eventos.iter().any(|evento| evento.id == *id))
            .collect();
        if confirmados.is_empty() {
            return Err(ErrorApi { estado: 502 });
        }
        let (pendientes, descartados) = {
            let mut cola = bloqueo(&self.cola);
            cola.confirmar(&confirmados)?;
            cola.estado()
        };
        let mut estado = bloqueo(&self.estado);
        estado.pendientes = pendientes;
        estado.descartados = descartados;
        Ok(())
    }
}
