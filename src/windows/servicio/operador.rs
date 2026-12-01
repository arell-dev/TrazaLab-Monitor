use std::collections::VecDeque;
use std::io;
use std::mem::size_of;
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    GetActiveProcessorCount, GetCurrentProcess, GetProcessTimes,
};

use super::{EstadoLocal, bloqueo};
use crate::windows::infraestructura::api::{Api, ErrorApi};
use crate::windows::infraestructura::persistencia::Configuracion;
use crate::windows::protocolo::{
    Conexion, Equipo, Informacion, Respuesta, Resumen, Sesion, Solicitud,
};

const LEASE_LOCAL: Duration = Duration::from_secs(20);
const MAX_SESIONES_LOCALES: usize = 16;

pub struct ServicioConsola {
    api: Api,
    configuracion: Arc<Configuracion>,
    estado: Arc<Mutex<EstadoLocal>>,
    inventario: SyncSender<()>,
    autorizaciones: VecDeque<(String, Instant)>,
    cpu: Option<(Instant, u64)>,
}

impl ServicioConsola {
    pub fn abrir(
        configuracion: Arc<Configuracion>,
        estado: Arc<Mutex<EstadoLocal>>,
        inventario: SyncSender<()>,
    ) -> io::Result<Self> {
        Ok(Self {
            api: Api::abrir(&configuracion.origen)?,
            configuracion,
            estado,
            inventario,
            autorizaciones: VecDeque::new(),
            cpu: None,
        })
    }

    pub fn atender(&mut self, solicitud: Solicitud) -> Respuesta {
        match self.despachar(solicitud) {
            Ok(datos) => Respuesta { estado: 200, datos },
            Err(error) => Respuesta {
                estado: error.estado,
                datos: Value::Null,
            },
        }
    }

    fn despachar(&mut self, solicitud: Solicitud) -> Result<Value, ErrorApi> {
        let token_equipo = &self.configuracion.token;
        match solicitud {
            Solicitud::Informacion => serializar(Informacion {
                instalacion_id: self.configuracion.instalacion_id,
                perfil_compartido: self.configuracion.perfil_compartido,
            }),
            Solicitud::Entrar { correo, codigo } => {
                let sesion = self.api.enviar(
                    "sesion",
                    Some(token_equipo),
                    json!({ "correo": correo, "codigo": codigo }),
                )?;
                self.iniciar_sesion(sesion)
            }
            Solicitud::Renovar { renovacion } => {
                let sesion = self.api.enviar(
                    "sesion/renovar",
                    Some(token_equipo),
                    json!({ "renovacion": renovacion }),
                )?;
                self.iniciar_sesion(sesion)
            }
            Solicitud::Cerrar { revocacion } => {
                self.autorizaciones.clear();
                self.api.enviar(
                    "sesion/cerrar",
                    Some(token_equipo),
                    json!({ "revocacion": revocacion }),
                )
            }
            Solicitud::Resumen { token } => {
                self.autorizar(&token)?;
                let (cpu_porcentaje, ram_bytes) = medir(&mut self.cpu);
                let estado = bloqueo(&self.estado);
                serializar(Resumen {
                    equipo: estado.equipo.clone(),
                    serie_detectada: estado.inventario.serie_detectada.clone(),
                    cpu_porcentaje,
                    ram_bytes,
                    pendientes: estado.pendientes,
                    descartados: estado.descartados,
                    error_coleccion: estado.error_coleccion.clone(),
                })
            }
            Solicitud::Componentes { token, actualizar } => {
                self.autorizar(&token)?;
                if actualizar {
                    let _ = self.inventario.try_send(());
                }
                serializar(&bloqueo(&self.estado).inventario)
            }
            Solicitud::Eventos { token } => {
                self.autorizar(&token)?;
                serializar(&bloqueo(&self.estado).recientes)
            }
            Solicitud::Conexion { token } => {
                self.autorizar(&token)?;
                let inicio = Instant::now();
                let equipo: Equipo = self.api.enviar("conexion", Some(&token), json!({}))?;
                bloqueo(&self.estado).equipo = equipo.clone();
                serializar(Conexion {
                    equipo,
                    milisegundos: inicio.elapsed().as_millis(),
                })
            }
            Solicitud::Mantenimiento { token, activo } => {
                self.autorizar(&token)?;
                let equipo: Equipo =
                    self.api
                        .actualizar("mantenimiento", &token, json!({ "activo": activo }))?;
                bloqueo(&self.estado).equipo = equipo.clone();
                serializar(equipo)
            }
        }
    }

    fn iniciar_sesion(&mut self, sesion: Sesion) -> Result<Value, ErrorApi> {
        self.recordar(
            &sesion.token,
            LEASE_LOCAL.min(Duration::from_secs(sesion.expira_en)),
        );
        serializar(sesion)
    }

    fn autorizar(&mut self, token: &str) -> Result<(), ErrorApi> {
        self.autorizaciones
            .retain(|(_, vence)| Instant::now() < *vence);
        if self
            .autorizaciones
            .iter()
            .any(|(autorizado, _)| autorizado == token)
        {
            return Ok(());
        }
        let equipo: Equipo = self.api.obtener("sesion/identidad", token)?;
        if equipo.id != self.configuracion.equipo.id {
            return Err(ErrorApi { estado: 403 });
        }
        self.recordar(token, LEASE_LOCAL);
        bloqueo(&self.estado).equipo = equipo;
        Ok(())
    }

    fn recordar(&mut self, token: &str, vigencia: Duration) {
        if self.autorizaciones.len() == MAX_SESIONES_LOCALES {
            self.autorizaciones.pop_back();
        }
        self.autorizaciones
            .push_front((token.to_owned(), Instant::now() + vigencia));
    }
}

fn serializar(datos: impl Serialize) -> Result<Value, ErrorApi> {
    serde_json::to_value(datos).map_err(|_| ErrorApi { estado: 500 })
}

fn medir(anterior: &mut Option<(Instant, u64)>) -> (Option<f64>, Option<usize>) {
    let proceso = unsafe { GetCurrentProcess() };
    let ahora = Instant::now();
    let cpu = tiempo_cpu(proceso).and_then(|ticks| {
        let calculado = anterior.and_then(|(inicio, previo)| {
            let intervalo = ahora.duration_since(inicio).as_secs_f64();
            let nucleos = unsafe { GetActiveProcessorCount(u16::MAX) }.max(1);
            (intervalo >= 0.25).then(|| {
                100.0 * ticks.saturating_sub(previo) as f64
                    / 10_000_000.0
                    / intervalo
                    / f64::from(nucleos)
            })
        });
        if anterior.is_none() || calculado.is_some() {
            *anterior = Some((ahora, ticks));
        }
        calculado
    });
    let mut memoria = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..PROCESS_MEMORY_COUNTERS::default()
    };
    let ram = (unsafe {
        GetProcessMemoryInfo(
            proceso,
            &mut memoria,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    } != 0)
        .then_some(memoria.WorkingSetSize);
    (cpu, ram)
}

fn tiempo_cpu(proceso: HANDLE) -> Option<u64> {
    let mut creacion = FILETIME::default();
    let mut salida = FILETIME::default();
    let mut nucleo = FILETIME::default();
    let mut usuario = FILETIME::default();
    let exito = unsafe {
        GetProcessTimes(
            proceso,
            &mut creacion,
            &mut salida,
            &mut nucleo,
            &mut usuario,
        )
    };
    (exito != 0).then(|| {
        let ticks = |fecha: FILETIME| {
            (u64::from(fecha.dwHighDateTime) << 32) | u64::from(fecha.dwLowDateTime)
        };
        ticks(nucleo).saturating_add(ticks(usuario))
    })
}
