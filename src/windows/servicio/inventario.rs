use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr::null_mut;

use serde::Deserialize;
use uuid::Uuid;
use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::{CheckTokenMembership, CreateWellKnownSid, WinLocalServiceSid};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, WaitForMultipleObjects};
use wmi::WMIConnection;

use crate::windows::infraestructura::api::revisar;
use crate::windows::infraestructura::recursos::Handle;
use crate::windows::protocolo::{ComponenteFisico, EstadoLectura, Inventario, hash_estable};

const MAXIMO_INVENTARIO: u64 = 128 * 1024;
const MAXIMO_DATOS_EVENTO: usize = 30_000;

pub(in crate::windows) fn exportar_lectura() -> io::Result<()> {
    if !cfg!(feature = "ensayo-local") && !cuenta_servicio()? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Lectura reservada al servicio.",
        ));
    }
    serde_json::to_writer(io::stdout().lock(), &leer()).map_err(io::Error::other)
}

fn cuenta_servicio() -> io::Result<bool> {
    let mut sid = [0u32; 17];
    let mut bytes = size_of_val(&sid) as u32;
    let sid = sid.as_mut_ptr().cast();
    let mut pertenece = 0;
    // El SID se compara contra el token efectivo de Windows.
    revisar(unsafe { CreateWellKnownSid(WinLocalServiceSid, null_mut(), sid, &mut bytes) })?;
    revisar(unsafe { CheckTokenMembership(null_mut(), sid, &mut pertenece) })?;
    Ok(pertenece != 0)
}

pub(super) fn leer_separado(ruta: &Path, parada: &Handle) -> io::Result<Inventario> {
    let mut salida = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(ruta.join(format!("inventario-{}.tmp", Uuid::new_v4())))?;
    let mut lector = Command::new(std::env::current_exe()?)
        .arg("--inventario-interno")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::from(salida.try_clone()?))
        .stderr(Stdio::null())
        .spawn()?;
    let eventos = [parada.raw(), lector.as_raw_handle().cast()];
    // El primero que termine cancela la espera sin mantener proveedores WMI en el servicio.
    let resultado = unsafe { WaitForMultipleObjects(2, eventos.as_ptr(), 0, 15_000) };
    if resultado != WAIT_OBJECT_0 + 1 {
        let error = match resultado {
            WAIT_OBJECT_0 => io::Error::from(io::ErrorKind::Interrupted),
            WAIT_TIMEOUT => io::Error::from(io::ErrorKind::TimedOut),
            _ => io::Error::last_os_error(),
        };
        let _ = lector.kill();
        let _ = lector.wait();
        return Err(error);
    }
    if !lector.wait()?.success() || salida.metadata()?.len() > MAXIMO_INVENTARIO {
        return Err(io::Error::other(
            "La lectura del inventario no terminó correctamente.",
        ));
    }
    salida.seek(SeekFrom::Start(0))?;
    serde_json::from_reader(salida.take(MAXIMO_INVENTARIO)).map_err(io::Error::other)
}

fn leer() -> Inventario {
    let Ok(conexion) = WMIConnection::new() else {
        return Inventario::default();
    };
    let serie_detectada = conexion
        .raw_query::<SerieBios>("SELECT SerialNumber FROM Win32_BIOS")
        .ok()
        .and_then(|mut filas| filas.pop())
        .and_then(|bios| valor_informado(bios.serial_number));
    let (mut componentes, mut consultas_exitosas) = leer_componentes(&conexion);
    if let Some(perifericos) = leer_perifericos(&conexion) {
        componentes.extend(perifericos);
        consultas_exitosas += 1;
    }

    componentes
        .sort_unstable_by(|primero, segundo| primero.identificador.cmp(&segundo.identificador));
    let truncado = componentes.len() > 48;
    componentes.truncate(48);
    let estado = match (consultas_exitosas, truncado) {
        (0, _) => EstadoLectura::NoDisponible,
        (7, false) => EstadoLectura::Disponible,
        _ => EstadoLectura::Parcial,
    };
    let mut inventario = Inventario {
        serie_detectada,
        estado,
        componentes,
    };
    while serde_json::to_vec(&inventario).is_ok_and(|datos| datos.len() > MAXIMO_DATOS_EVENTO) {
        inventario.componentes.pop();
        inventario.estado = EstadoLectura::Parcial;
    }
    inventario
}

pub(in crate::windows) fn datos_equipo_instalacion() -> DatosEquipo {
    let Ok(conexion) = WMIConnection::new() else {
        return DatosEquipo::default();
    };
    let numero_serie = conexion
        .raw_query::<SerieBios>("SELECT SerialNumber FROM Win32_BIOS")
        .ok()
        .and_then(|mut filas| filas.pop())
        .and_then(|bios| valor_informado(bios.serial_number));
    let (marca, modelo) = conexion
        .raw_query::<SistemaComputo>("SELECT Manufacturer, Model FROM Win32_ComputerSystem")
        .ok()
        .and_then(|mut filas| filas.pop())
        .map(|sistema| {
            (
                valor_informado(sistema.manufacturer),
                valor_informado(sistema.model),
            )
        })
        .unwrap_or_default();
    DatosEquipo {
        numero_serie,
        marca,
        modelo,
    }
}

#[derive(Default)]
pub(in crate::windows) struct DatosEquipo {
    pub numero_serie: Option<String>,
    pub marca: Option<String>,
    pub modelo: Option<String>,
}

fn leer_componentes(conexion: &WMIConnection) -> (Vec<ComponenteFisico>, usize) {
    let mut componentes = Vec::new();
    let mut consultas_exitosas = 0;
    consultas_exitosas += usize::from(agregar_componentes(
        &mut componentes,
        conexion.raw_query::<PlacaBase>(
            "SELECT Product, Manufacturer, Model, SerialNumber, PartNumber FROM Win32_BaseBoard",
        ),
        "placa_base",
        |fila| {
            (
                fila.product,
                fila.manufacturer,
                fila.model,
                fila.serial_number,
                fila.part_number,
                None,
            )
        },
    ));
    consultas_exitosas += usize::from(agregar_componentes(
        &mut componentes,
        conexion
            .raw_query::<Procesador>("SELECT Name, Manufacturer, ProcessorId FROM Win32_Processor"),
        "procesador",
        |fila| {
            (
                fila.name.clone(),
                fila.manufacturer,
                fila.name,
                None,
                None,
                None,
            )
        },
    ));
    consultas_exitosas += usize::from(agregar_componentes(
        &mut componentes,
        conexion.raw_query::<Video>(
            "SELECT Name, AdapterCompatibility, VideoProcessor FROM Win32_VideoController",
        ),
        "gpu",
        |fila| {
            (
                fila.name.clone(),
                fila.adapter_compatibility,
                fila.video_processor,
                None,
                None,
                None,
            )
        },
    ));
    consultas_exitosas += usize::from(agregar_componentes(
        &mut componentes,
        conexion.raw_query::<MemoriaFisica>("SELECT DeviceLocator, Manufacturer, PartNumber, SerialNumber, Capacity, Speed FROM Win32_PhysicalMemory"),
        "memoria_ram",
        |fila| (fila.device_locator.clone(), fila.manufacturer, fila.part_number.clone(), fila.serial_number, fila.part_number, fila.capacity),
    ));
    consultas_exitosas += usize::from(agregar_componentes(
        &mut componentes,
        conexion.raw_query::<UnidadDisco>(
            "SELECT Model, Manufacturer, SerialNumber, Size, PNPDeviceID FROM Win32_DiskDrive",
        ),
        "unidad_almacenamiento",
        |fila| {
            (
                fila.model.clone(),
                fila.manufacturer,
                fila.model,
                fila.serial_number,
                None,
                fila.size,
            )
        },
    ));
    if let Ok(monitores) = leer_monitores() {
        consultas_exitosas += 1;
        componentes.extend(monitores);
    }
    (componentes, consultas_exitosas)
}

fn leer_monitores() -> Result<Vec<ComponenteFisico>, wmi::WMIError> {
    let conexion = WMIConnection::with_namespace_path("ROOT\\wmi")?;
    Ok(conexion
        .raw_query::<MonitorEdid>("SELECT Active, InstanceName, ManufacturerName, ProductCodeID, SerialNumberID, UserFriendlyName FROM WmiMonitorID")?
        .into_iter()
        .filter(|monitor| monitor.active)
        .map(|monitor| {
            let fabricante = texto_edid(&monitor.manufacturer_name);
            let nombre = texto_edid(&monitor.user_friendly_name);
            let numero_serie = texto_edid(&monitor.serial_number_id);
            let codigo_modelo = monitor
                .product_code_id
                .iter()
                .take(2)
                .map(|byte| format!("{byte:02X}"))
                .collect::<String>();
            ComponenteFisico {
                identificador: format!("monitor-{:016x}", hash_estable(&monitor.instance_name)),
                tipo: "monitor".to_owned(),
                nombre: valor_informado(nombre),
                fabricante: valor_informado(fabricante),
                modelo: valor_informado(Some(codigo_modelo)),
                numero_serie: valor_informado(numero_serie),
                numero_pieza: None,
                capacidad_bytes: None,
            }
        })
        .collect())
}

fn texto_edid(valor: &[u16]) -> Option<String> {
    let texto = String::from_utf16_lossy(valor);
    let texto = texto.trim_matches('\0').trim().to_owned();
    (!texto.is_empty()).then_some(texto)
}

fn agregar_componentes<T: for<'de> Deserialize<'de>>(
    componentes: &mut Vec<ComponenteFisico>,
    filas: Result<Vec<T>, wmi::WMIError>,
    tipo: &str,
    mut campos: impl FnMut(
        T,
    ) -> (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<u64>,
    ),
) -> bool {
    let Ok(filas) = filas else {
        return false;
    };
    for (indice, fila) in filas.into_iter().enumerate() {
        let (nombre, fabricante, modelo, numero_serie, numero_pieza, capacidad_bytes) =
            campos(fila);
        componentes.push(ComponenteFisico {
            identificador: format!("{tipo}-{indice}"),
            tipo: tipo.to_owned(),
            nombre: nombre.and_then(limpiar_valor),
            fabricante: fabricante.and_then(limpiar_valor),
            modelo: modelo.and_then(limpiar_valor),
            numero_serie: numero_serie.and_then(limpiar_valor),
            numero_pieza: numero_pieza.and_then(limpiar_valor),
            capacidad_bytes,
        });
    }
    true
}

fn leer_perifericos(conexion: &WMIConnection) -> Option<Vec<ComponenteFisico>> {
    let consulta = "SELECT PNPClass, PNPDeviceID, Name, Manufacturer, ConfigManagerErrorCode FROM Win32_PnPEntity WHERE PNPClass = 'Keyboard' OR PNPClass = 'Mouse'";
    let dispositivos = conexion.raw_query::<DispositivoPnp>(consulta).ok()?;
    Some(
        dispositivos
            .into_iter()
            .filter(|dispositivo| dispositivo.config_manager_error_code == Some(0))
            .filter_map(|dispositivo| {
                let instancia = dispositivo.pnp_device_id?;
                let clase = dispositivo.pnp_class?;
                let tipo = match clase.to_ascii_lowercase().as_str() {
                    "keyboard" => "teclado",
                    "mouse" => "mouse",
                    _ => return None,
                };
                Some(ComponenteFisico {
                    identificador: format!("pnp-{:016x}", hash_estable(&instancia)),
                    tipo: tipo.to_owned(),
                    nombre: valor_informado(dispositivo.name),
                    fabricante: valor_informado(dispositivo.manufacturer),
                    modelo: None,
                    numero_serie: None,
                    numero_pieza: None,
                    capacidad_bytes: None,
                })
            })
            .collect(),
    )
}

fn valor_informado(valor: Option<String>) -> Option<String> {
    valor.and_then(limpiar_valor)
}

fn limpiar_valor(valor: String) -> Option<String> {
    let valor = valor.trim().to_owned();
    if valor.is_empty()
        || matches!(
            valor.to_ascii_lowercase().as_str(),
            "unknown" | "default string" | "to be filled by o.e.m." | "system serial number"
        )
        || valor == "0"
    {
        return None;
    }
    Some(valor.chars().take(160).collect())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SerieBios {
    serial_number: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SistemaComputo {
    manufacturer: Option<String>,
    model: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PlacaBase {
    product: Option<String>,
    manufacturer: Option<String>,
    model: Option<String>,
    serial_number: Option<String>,
    part_number: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Procesador {
    name: Option<String>,
    manufacturer: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Video {
    name: Option<String>,
    adapter_compatibility: Option<String>,
    video_processor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MemoriaFisica {
    device_locator: Option<String>,
    manufacturer: Option<String>,
    part_number: Option<String>,
    serial_number: Option<String>,
    capacity: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UnidadDisco {
    model: Option<String>,
    manufacturer: Option<String>,
    serial_number: Option<String>,
    size: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DispositivoPnp {
    pnp_class: Option<String>,
    pnp_device_id: Option<String>,
    name: Option<String>,
    manufacturer: Option<String>,
    config_manager_error_code: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MonitorEdid {
    active: bool,
    instance_name: String,
    manufacturer_name: Vec<u16>,
    product_code_id: Vec<u16>,
    serial_number_id: Vec<u16>,
    user_friendly_name: Vec<u16>,
}

#[cfg(test)]
mod tests {
    use super::{hash_estable, valor_informado};

    #[test]
    fn filtra_series_genericas_y_conserva_un_numero_real() {
        assert_eq!(valor_informado(Some(" Default String ".to_owned())), None);
        assert_eq!(valor_informado(Some("0".to_owned())), None);
        assert_eq!(
            valor_informado(Some("SN123".to_owned())),
            Some("SN123".to_owned())
        );
    }

    #[test]
    fn identificador_de_dispositivo_es_estable_y_no_expone_el_id_original() {
        assert_eq!(hash_estable("USB-1"), hash_estable("USB-1"));
        assert_ne!(hash_estable("USB-1"), hash_estable("USB-2"));
    }
}
