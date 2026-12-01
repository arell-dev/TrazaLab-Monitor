use std::io;
use std::mem::size_of;
use std::ptr::{null, null_mut};

use serde::Serialize;
use serde::de::DeserializeOwned;
use windows_sys::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_READ_DATA,
    FILE_WRITE_DATA, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT, SYNCHRONIZE, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_HANDLE,
    SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
    SERVICE_STATUS_PROCESS,
};
use windows_sys::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};

use super::api::{ErrorApi, revisar, wide};
use super::recursos::Handle;
use crate::windows::protocolo::{Respuesta, Solicitud};

pub const NOMBRE_SERVICIO: &str = "TrazaLabMonitor";
const NOMBRE_TUBERIA: &str = r"\\.\pipe\TrazaLabMonitor";
const MAX_SOLICITUD: usize = 8 * 1024;
const MAX_RESPUESTA: usize = 128 * 1024;

pub struct Contexto {
    pub nombre: String,
    #[cfg(feature = "ensayo-local")]
    pid_ensayo: Option<std::path::PathBuf>,
}

impl Contexto {
    pub fn servicio() -> Self {
        Self {
            nombre: NOMBRE_TUBERIA.to_owned(),
            #[cfg(feature = "ensayo-local")]
            pid_ensayo: None,
        }
    }

    #[cfg(feature = "ensayo-local")]
    pub fn ensayo(directorio: &std::path::Path) -> io::Result<Self> {
        let directorio = directorio.canonicalize()?;
        let referencia = crate::windows::protocolo::hash_estable(
            &directorio.to_string_lossy().to_ascii_lowercase(),
        );
        Ok(Self {
            nombre: format!("{NOMBRE_TUBERIA}-ensayo-{referencia:016x}"),
            pid_ensayo: Some(directorio.join("ensayo.pid")),
        })
    }

    fn pid(&self) -> io::Result<u32> {
        #[cfg(feature = "ensayo-local")]
        if let Some(ruta) = &self.pid_ensayo {
            return std::fs::read_to_string(ruta)?
                .trim()
                .parse()
                .map_err(io::Error::other);
        }
        pid_servicio()
    }

    pub fn consultar<T: DeserializeOwned>(&self, solicitud: Solicitud) -> Result<T, ErrorApi> {
        let conexion = self.conectar()?;
        let canal = Canal {
            conexion: &conexion,
            parada: None,
        };
        canal.enviar(&solicitud, MAX_SOLICITUD, 2_000)?;
        let respuesta: Respuesta = canal.recibir(MAX_RESPUESTA, 15_000)?;
        let _ = canal.escribir(&[1], 1_000);
        if respuesta.estado != 200 {
            return Err(ErrorApi {
                estado: respuesta.estado,
            });
        }
        serde_json::from_value(respuesta.datos).map_err(|_| ErrorApi { estado: 502 })
    }

    fn conectar(&self) -> io::Result<Handle> {
        let nombre = wide(&self.nombre);
        let pid = self.pid()?;
        // Se impide que el servidor de la tuberia suplante a este cliente.
        let abrir = || {
            Handle::nuevo(unsafe {
                CreateFileW(
                    nombre.as_ptr(),
                    FILE_READ_DATA | FILE_WRITE_DATA | SYNCHRONIZE,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    null_mut(),
                )
            })
        };
        let conexion = match abrir() {
            Ok(conexion) => conexion,
            Err(error) if error.raw_os_error() == Some(231) => {
                revisar(unsafe { WaitNamedPipeW(nombre.as_ptr(), 1_000) })?;
                abrir()?
            }
            Err(error) => return Err(error),
        };
        let mut pid_extremo = 0;
        revisar(unsafe { GetNamedPipeServerProcessId(conexion.raw(), &mut pid_extremo) })?;
        if pid != pid_extremo {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "La tuberia no pertenece al servicio TrazaLab.",
            ));
        }
        Ok(conexion)
    }
}

pub fn preparar(contexto: &Contexto) -> io::Result<Handle> {
    let nombre = wide(&contexto.nombre);
    // Solo SYSTEM, administradores, LocalService y usuarios interactivos locales.
    // El cliente recibe READ_DATA y WRITE_DATA sin el derecho CREATE_PIPE_INSTANCE.
    let sddl = wide("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;LS)(A;;GA;;;OW)(A;;0x00100003;;;IU)");
    let mut descriptor = null_mut();
    revisar(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    })?;
    let atributos = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // Conservamos la primera instancia abierta hasta que termina el servicio.
    let conexion = Handle::nuevo(unsafe {
        CreateNamedPipeW(
            nombre.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            4096,
            0,
            &atributos,
        )
    });
    unsafe { LocalFree(descriptor) };
    conexion
}

pub fn servir(
    conexion: Handle,
    parada: &Handle,
    mut atender: impl FnMut(Solicitud) -> Respuesta,
) -> io::Result<()> {
    let canal = Canal {
        conexion: &conexion,
        parada: Some(parada),
    };
    loop {
        canal.operar(INFINITE, |evento, _| unsafe {
            ConnectNamedPipe(conexion.raw(), evento)
        })?;
        let _ = (|| {
            let solicitud = canal.recibir(MAX_SOLICITUD, 2_000)?;
            let respuesta = atender(solicitud);
            canal.enviar(&respuesta, MAX_RESPUESTA, 2_000)?;
            // Se espera un ACK corto antes de desechar bytes de una conexion.
            let mut confirmacion = [0];
            canal.leer(&mut confirmacion, 1_000)
        })();
        unsafe { DisconnectNamedPipe(conexion.raw()) };
    }
}

struct Canal<'a> {
    conexion: &'a Handle,
    parada: Option<&'a Handle>,
}

impl Canal<'_> {
    fn recibir<T: DeserializeOwned>(&self, limite: usize, espera: u32) -> io::Result<T> {
        let mut largo = [0; 4];
        self.leer(&mut largo, espera)?;
        let largo = u32::from_le_bytes(largo) as usize;
        if largo == 0 || largo > limite {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Mensaje local demasiado largo.",
            ));
        }
        let mut datos = vec![0; largo];
        let resultado = self
            .leer(&mut datos, espera)
            .and_then(|()| serde_json::from_slice(&datos).map_err(io::Error::other));
        datos.fill(0);
        resultado
    }

    fn enviar(&self, datos: &impl Serialize, limite: usize, espera: u32) -> io::Result<()> {
        let mut bytes = serde_json::to_vec(datos).map_err(io::Error::other)?;
        if bytes.len() > limite {
            bytes.fill(0);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Mensaje local demasiado largo.",
            ));
        }
        let largo = (bytes.len() as u32).to_le_bytes();
        let resultado = self
            .escribir(&largo, espera)
            .and_then(|()| self.escribir(&bytes, espera));
        bytes.fill(0);
        resultado
    }

    fn leer(&self, mut bytes: &mut [u8], espera: u32) -> io::Result<()> {
        while !bytes.is_empty() {
            let leidos = self.operar(espera, |evento, cantidad| unsafe {
                ReadFile(
                    self.conexion.raw(),
                    bytes.as_mut_ptr(),
                    bytes.len() as u32,
                    cantidad,
                    evento,
                )
            })? as usize;
            if leidos == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "La conexion local se cerro.",
                ));
            }
            bytes = &mut bytes[leidos..];
        }
        Ok(())
    }

    fn escribir(&self, mut bytes: &[u8], espera: u32) -> io::Result<()> {
        while !bytes.is_empty() {
            let escritos = self.operar(espera, |evento, cantidad| unsafe {
                WriteFile(
                    self.conexion.raw(),
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    cantidad,
                    evento,
                )
            })? as usize;
            if escritos == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "La conexion local se cerro.",
                ));
            }
            bytes = &bytes[escritos..];
        }
        Ok(())
    }

    fn operar(
        &self,
        espera: u32,
        iniciar: impl FnOnce(*mut OVERLAPPED, *mut u32) -> i32,
    ) -> io::Result<u32> {
        let evento = Handle::evento()?;
        let mut operacion = OVERLAPPED {
            hEvent: evento.raw(),
            ..OVERLAPPED::default()
        };
        let mut procesados = 0;
        if iniciar(&mut operacion, &mut procesados) != 0 {
            return Ok(procesados);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(codigo) if codigo == ERROR_PIPE_CONNECTED as i32 => return Ok(0),
            Some(codigo) if codigo == ERROR_IO_PENDING as i32 => {}
            _ => return Err(error),
        }
        let eventos = [evento.raw(), self.parada.map_or(null_mut(), Handle::raw)];
        let cantidad = 1 + u32::from(self.parada.is_some());
        let resultado = unsafe { WaitForMultipleObjects(cantidad, eventos.as_ptr(), 0, espera) };
        if resultado == WAIT_OBJECT_0 {
            revisar(unsafe {
                GetOverlappedResult(self.conexion.raw(), &operacion, &mut procesados, 0)
            })?;
            return Ok(procesados);
        }
        // Si vence la espera, se drena la operacion antes de liberar buffers y OVERLAPPED.
        unsafe {
            CancelIoEx(self.conexion.raw(), &operacion);
            GetOverlappedResult(self.conexion.raw(), &operacion, &mut procesados, 1);
        }
        let tipo = if resultado == WAIT_TIMEOUT {
            io::ErrorKind::TimedOut
        } else {
            io::ErrorKind::Interrupted
        };
        Err(io::Error::new(tipo, "Se interrumpio la operacion local."))
    }
}

fn pid_servicio() -> io::Result<u32> {
    let scm = ManejadorScm::nuevo(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) })?;
    let nombre = wide(NOMBRE_SERVICIO);
    let servicio =
        ManejadorScm::nuevo(unsafe { OpenServiceW(scm.0, nombre.as_ptr(), SERVICE_QUERY_STATUS) })?;
    let mut estado = SERVICE_STATUS_PROCESS::default();
    let mut bytes = 0;
    revisar(unsafe {
        QueryServiceStatusEx(
            servicio.0,
            SC_STATUS_PROCESS_INFO,
            (&mut estado as *mut SERVICE_STATUS_PROCESS).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut bytes,
        )
    })?;
    if estado.dwCurrentState != SERVICE_RUNNING || estado.dwProcessId == 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "El servicio TrazaLab Monitor no esta activo.",
        ));
    }
    Ok(estado.dwProcessId)
}

struct ManejadorScm(SC_HANDLE);

impl ManejadorScm {
    fn nuevo(valor: SC_HANDLE) -> io::Result<Self> {
        if valor.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(valor))
    }
}

impl Drop for ManejadorScm {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}
