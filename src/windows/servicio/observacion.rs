use std::ffi::c_void;
use std::fs;
use std::io;
use std::mem::{offset_of, size_of};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;

use serde_json::json;
use uuid::Uuid;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
    CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_EVENT_DATA_0_0,
    CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_0, CM_NOTIFY_FILTER_0_0,
    CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification, CM_Unregister_Notification,
    CR_SUCCESS, HCMNOTIFICATION,
};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, WAIT_OBJECT_0};
use windows_sys::Win32::System::EventLog::{
    EVT_HANDLE, EVT_RENDER_FLAGS, EVT_VARIANT, EvtClose, EvtCreateBookmark, EvtCreateRenderContext,
    EvtNext, EvtRender, EvtRenderBookmark, EvtRenderContextSystem, EvtRenderEventValues,
    EvtSubscribe, EvtSubscribeStartAfterBookmark, EvtSubscribeStartAtOldestRecord,
    EvtSystemEventID, EvtSystemEventRecordId, EvtSystemProviderName, EvtSystemTimeCreated,
    EvtUpdateBookmark, EvtVarTypeFileTime, EvtVarTypeString, EvtVarTypeUInt16, EvtVarTypeUInt64,
};
use windows_sys::Win32::System::Threading::{INFINITE, ResetEvent, WaitForMultipleObjects};
use windows_sys::core::GUID;

use crate::windows::infraestructura::api::{revisar, wide};
use crate::windows::infraestructura::recursos::Handle;
use crate::windows::protocolo::{Evento, Inventario, TipoEvento, ahora_ms, hash_estable};

const CONSULTA_WINDOWS: &str = "*[System[TimeCreated[timediff(@SystemTime) <= 172800000] and ((Provider[@Name='Microsoft-Windows-Kernel-PnP'] and EventID=219) or (Provider[@Name='Microsoft-Windows-DriverFrameworks-UserMode'] and (EventID=10110 or EventID=10111)) or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='disk'] and (EventID=7 or EventID=51 or EventID=153)))]]";

pub enum Captura {
    Detener,
    Pnp {
        agregado: bool,
        tipo: &'static str,
        referencia: u64,
        fecha_ms: u64,
    },
    Registro {
        evento: Evento,
        marcador: Vec<u16>,
    },
    ErrorRegistro,
    Inventario(Inventario),
}

struct ContextoPnp {
    emisor: SyncSender<Captura>,
    perdidos: Arc<AtomicU64>,
    tipo: &'static str,
}

pub struct SuscripcionPnp {
    registro: HCMNOTIFICATION,
    _contexto: Box<ContextoPnp>,
}

impl SuscripcionPnp {
    pub fn registrar(emisor: &SyncSender<Captura>, perdidos: &Arc<AtomicU64>) -> Vec<Self> {
        // Interfaces USB, teclado, mouse, monitor y disco, definidas por Windows.
        let interfaces = [
            (0xa5dcbf10_6530_11d2_901f_00c04fb951ed, "usb"),
            (0x884b96c3_56ef_11d1_bc8c_00a0c91405dd, "teclado"),
            (0x378de44c_56ef_11d1_bc8c_00a0c91405dd, "mouse"),
            (0xe6f07b5f_ee97_4a90_b076_33f57bf4eaa7, "monitor"),
            (0x53f56307_b6bf_11d0_94f2_00a0c91efb8b, "disco"),
        ];
        interfaces
            .into_iter()
            .filter_map(|(guid, tipo)| {
                let contexto = Box::new(ContextoPnp {
                    emisor: emisor.clone(),
                    perdidos: perdidos.clone(),
                    tipo,
                });
                let filtro = CM_NOTIFY_FILTER {
                    cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
                    FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
                    u: CM_NOTIFY_FILTER_0 {
                        DeviceInterface: CM_NOTIFY_FILTER_0_0 {
                            ClassGuid: GUID::from_u128(guid),
                        },
                    },
                    ..CM_NOTIFY_FILTER::default()
                };
                let mut registro = null_mut();
                // El contexto permanece vivo hasta que CM_Unregister_Notification drena sus callbacks.
                let estado = unsafe {
                    CM_Register_Notification(
                        &filtro,
                        (&*contexto as *const ContextoPnp).cast(),
                        Some(recibir_pnp),
                        &mut registro,
                    )
                };
                (estado == CR_SUCCESS).then_some(Self {
                    registro,
                    _contexto: contexto,
                })
            })
            .collect()
    }
}

impl Drop for SuscripcionPnp {
    fn drop(&mut self) {
        // La suscripcion se elimina fuera de su callback.
        unsafe { CM_Unregister_Notification(self.registro) };
    }
}

unsafe extern "system" fn recibir_pnp(
    _: HCMNOTIFICATION,
    contexto: *const c_void,
    accion: CM_NOTIFY_ACTION,
    datos: *const CM_NOTIFY_EVENT_DATA,
    bytes: u32,
) -> u32 {
    let agregado = match accion {
        CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL => true,
        CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL => false,
        _ => return 0,
    };
    let inicio =
        offset_of!(CM_NOTIFY_EVENT_DATA, u) + offset_of!(CM_NOTIFY_EVENT_DATA_0_0, SymbolicLink);
    if datos.is_null() || contexto.is_null() || bytes as usize <= inicio {
        return 0;
    }
    // Win32 entrega una estructura de longitud variable. Se lee solo el prefijo recibido.
    let referencia = unsafe {
        let longitud = ((bytes as usize - inicio) / 2).min(1024);
        let enlace =
            std::slice::from_raw_parts(datos.cast::<u8>().add(inicio).cast::<u16>(), longitud);
        let fin = enlace
            .iter()
            .position(|caracter| *caracter == 0)
            .unwrap_or(enlace.len());
        hash_estable(&String::from_utf16_lossy(&enlace[..fin]))
    };
    // La suscripcion conserva el contexto durante cualquier callback activo.
    let contexto = unsafe { &*contexto.cast::<ContextoPnp>() };
    let captura = Captura::Pnp {
        agregado,
        tipo: contexto.tipo,
        referencia,
        fecha_ms: ahora_ms(),
    };
    if contexto.emisor.try_send(captura).is_err() {
        contexto.perdidos.fetch_add(1, Ordering::Relaxed);
    }
    0
}

pub fn vigilar_registro(
    emisor: &SyncSender<Captura>,
    parada: &Handle,
    ruta: &Path,
) -> io::Result<()> {
    let notificacion = Handle::evento()?;
    let marcador_previo = leer_marcador(ruta);
    let (suscripcion, marcador) = abrir_registro(&notificacion, &marcador_previo)?;
    let contexto =
        EventoHandle::nuevo(unsafe { EvtCreateRenderContext(0, null(), EvtRenderContextSystem) })?;
    let eventos = [parada.raw(), notificacion.raw()];
    loop {
        // Ambos eventos siguen siendo validos hasta salir de esta funcion.
        match unsafe { WaitForMultipleObjects(eventos.len() as u32, eventos.as_ptr(), 0, INFINITE) }
        {
            WAIT_OBJECT_0 => return Ok(()),
            resultado if resultado == WAIT_OBJECT_0 + 1 => {
                revisar(unsafe { ResetEvent(notificacion.raw()) })?;
                if !recibir_lote(emisor, &suscripcion, &marcador, &contexto)? {
                    return Ok(());
                }
            }
            _ => return Err(io::Error::last_os_error()),
        }
    }
}

fn leer_marcador(ruta: &Path) -> Vec<u16> {
    let Ok(datos) = fs::read(ruta) else {
        return Vec::new();
    };
    if datos.len() > 16 * 1024 || datos.len() % 2 != 0 {
        return Vec::new();
    }
    datos
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect()
}

fn abrir_registro(
    notificacion: &Handle,
    previo: &[u16],
) -> io::Result<(EventoHandle, EventoHandle)> {
    let canal = wide("System");
    let consulta = wide(CONSULTA_WINDOWS);
    if previo.last() == Some(&0)
        && let Ok(marcador) = EventoHandle::nuevo(unsafe { EvtCreateBookmark(previo.as_ptr()) })
        && let Ok(suscripcion) = EventoHandle::nuevo(unsafe {
            EvtSubscribe(
                0,
                notificacion.raw(),
                canal.as_ptr(),
                consulta.as_ptr(),
                marcador.0,
                null(),
                None,
                EvtSubscribeStartAfterBookmark,
            )
        })
    {
        return Ok((suscripcion, marcador));
    }
    let marcador = EventoHandle::nuevo(unsafe { EvtCreateBookmark(null()) })?;
    let suscripcion = EventoHandle::nuevo(unsafe {
        EvtSubscribe(
            0,
            notificacion.raw(),
            canal.as_ptr(),
            consulta.as_ptr(),
            0,
            null(),
            None,
            EvtSubscribeStartAtOldestRecord,
        )
    })?;
    Ok((suscripcion, marcador))
}

fn recibir_lote(
    emisor: &SyncSender<Captura>,
    suscripcion: &EventoHandle,
    marcador: &EventoHandle,
    contexto: &EventoHandle,
) -> io::Result<bool> {
    loop {
        let mut registro = 0;
        let mut leidos = 0;
        if unsafe { EvtNext(suscripcion.0, 1, &mut registro, 0, 0, &mut leidos) } == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                Ok(true)
            } else {
                Err(error)
            };
        }
        let registro = EventoHandle::nuevo(registro)?;
        let evento = leer_evento(contexto.0, registro.0)?;
        revisar(unsafe { EvtUpdateBookmark(marcador.0, registro.0) })?;
        let dato = renderizar(0, marcador.0, EvtRenderBookmark)?;
        let marcador = dato.bytes_utf16();
        if emisor.send(Captura::Registro { evento, marcador }).is_err() {
            return Ok(false);
        }
    }
}

fn leer_evento(contexto: EVT_HANDLE, registro: EVT_HANDLE) -> io::Result<Evento> {
    let datos = renderizar(contexto, registro, EvtRenderEventValues)?;
    let minimo = EvtSystemEventRecordId as usize + 1;
    if (datos.bytes as usize) < minimo * size_of::<EVT_VARIANT>() || datos.campos < minimo as u32 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Registro Windows incompleto.",
        ));
    }
    // El buffer Vec<u64> tiene el alineamiento requerido por EVT_VARIANT.
    let valores = unsafe {
        std::slice::from_raw_parts(datos.alineado.as_ptr().cast::<EVT_VARIANT>(), minimo)
    };
    let proveedor = &valores[EvtSystemProviderName as usize];
    let id = &valores[EvtSystemEventID as usize];
    let record_id = &valores[EvtSystemEventRecordId as usize];
    let fecha = &valores[EvtSystemTimeCreated as usize];
    if proveedor.Type != EvtVarTypeString as u32
        || id.Type != EvtVarTypeUInt16 as u32
        || fecha.Type != EvtVarTypeFileTime as u32
        || record_id.Type != EvtVarTypeUInt64 as u32
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Registro Windows invalido.",
        ));
    }
    // El discriminante de cada union se verifico arriba.
    let (proveedor, id, record_id, fecha_ms) = unsafe {
        let nombre = proveedor.Anonymous.StringVal;
        if nombre.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Evento Windows sin proveedor.",
            ));
        }
        let inicio = datos.alineado.as_ptr() as usize;
        let fin = inicio + datos.bytes as usize;
        let direccion = nombre as usize;
        if !(inicio..fin).contains(&direccion) || !direccion.is_multiple_of(2) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Proveedor fuera del registro.",
            ));
        }
        let texto = std::slice::from_raw_parts(nombre, ((fin - direccion) / 2).min(128));
        let longitud = texto
            .iter()
            .position(|caracter| *caracter == 0)
            .unwrap_or(texto.len());
        (
            String::from_utf16_lossy(&texto[..longitud]),
            id.Anonymous.UInt16Val,
            record_id.Anonymous.UInt64Val,
            fecha
                .Anonymous
                .FileTimeVal
                .saturating_sub(116_444_736_000_000_000)
                / 10_000,
        )
    };
    let descripcion = match id {
        41 => "Windows detecto un cierre inesperado durante este arranque",
        219 => "Windows reporto un problema al cargar un controlador",
        10110 | 10111 => "Windows reporto un dispositivo o controlador sin respuesta",
        _ => "Windows reporto un evento del almacenamiento",
    };
    let mut evento = Evento::nuevo(
        TipoEvento::Windows,
        "Registro System de Windows",
        fecha_ms,
        json!({ "descripcion": descripcion, "proveedor": proveedor, "eventoWindows": id }),
    );
    // El marcador y la identidad del registro permiten repetir una entrega sin duplicarla.
    let mut identificador = [0u8; 16];
    identificador[..8].copy_from_slice(&record_id.to_be_bytes());
    identificador[8..].copy_from_slice(&fecha_ms.to_be_bytes());
    evento.id = Uuid::from_bytes(identificador);
    Ok(evento)
}

struct Renderizado {
    alineado: Vec<u64>,
    bytes: u32,
    campos: u32,
}

impl Renderizado {
    fn bytes_utf16(&self) -> Vec<u16> {
        // EvtRender con EvtRenderBookmark devuelve XML UTF-16 terminado en NUL.
        unsafe {
            std::slice::from_raw_parts(
                self.alineado.as_ptr().cast::<u16>(),
                (self.bytes / 2) as usize,
            )
            .to_vec()
        }
    }
}

fn renderizar(
    contexto: EVT_HANDLE,
    evento: EVT_HANDLE,
    flags: EVT_RENDER_FLAGS,
) -> io::Result<Renderizado> {
    let mut bytes = 0;
    let mut campos = 0;
    unsafe {
        EvtRender(
            contexto,
            evento,
            flags,
            0,
            null_mut(),
            &mut bytes,
            &mut campos,
        )
    };
    if bytes == 0 || bytes > 64 * 1024 {
        return Err(io::Error::last_os_error());
    }
    let mut alineado = vec![0u64; (bytes as usize).div_ceil(size_of::<u64>())];
    revisar(unsafe {
        EvtRender(
            contexto,
            evento,
            flags,
            bytes,
            alineado.as_mut_ptr().cast(),
            &mut bytes,
            &mut campos,
        )
    })?;
    Ok(Renderizado {
        alineado,
        bytes,
        campos,
    })
}

struct EventoHandle(EVT_HANDLE);

impl EventoHandle {
    fn nuevo(valor: EVT_HANDLE) -> io::Result<Self> {
        if valor == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(valor))
    }
}

impl Drop for EventoHandle {
    fn drop(&mut self) {
        unsafe { EvtClose(self.0) };
    }
}
