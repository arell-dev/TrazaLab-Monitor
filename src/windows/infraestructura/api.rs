//! Transporte saliente por HTTPS.

use std::ffi::c_void;
use std::fmt;
use std::io;
use std::ptr::{null, null_mut};

use serde::de::DeserializeOwned;
use serde_json::Value;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_COOKIES, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts,
};

const BASE: &str = "/api/v1/monitor/";
const MAXIMA_RESPUESTA: usize = 256 * 1024;

pub struct Api {
    conexion: HttpHandle,
    _sesion: HttpHandle,
}

struct HttpHandle(*mut c_void);

impl HttpHandle {
    fn nuevo(valor: *mut c_void) -> io::Result<Self> {
        if valor.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(valor))
    }

    fn configurar(&self, opcion: u32, valor: u32) -> io::Result<()> {
        // WinHTTP lee el DWORD durante la llamada.
        revisar(unsafe { WinHttpSetOption(self.0, opcion, (&valor as *const u32).cast(), 4) })
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        // Cada handle exitoso se cierra una sola vez.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ErrorApi {
    pub estado: u16,
}

impl fmt::Display for ErrorApi {
    fn fmt(&self, salida: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.estado {
            0 => write!(salida, "No se pudo contactar TrazaLab por HTTPS."),
            401 => write!(salida, "El acceso o el codigo no es valido."),
            403 => write!(salida, "La cuenta no tiene permiso para esta operacion."),
            409 => write!(salida, "El estado del equipo cambio. Revisa el resumen."),
            429 => write!(salida, "Demasiados intentos. Espera y vuelve a intentarlo."),
            estado => write!(salida, "TrazaLab devolvio HTTP {estado}."),
        }
    }
}

impl std::error::Error for ErrorApi {}

impl From<io::Error> for ErrorApi {
    fn from(_: io::Error) -> Self {
        Self { estado: 0 }
    }
}

impl Api {
    pub fn abrir(origen: &str) -> io::Result<Self> {
        let (host, puerto) = analizar_origen(origen)?;
        let agente = wide(&format!("TrazaLab Monitor/{}", env!("CARGO_PKG_VERSION")));
        // El modo sincrono mantiene cada sesion confinada a su trabajador.
        let sesion = HttpHandle::nuevo(unsafe {
            WinHttpOpen(
                agente.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            )
        })?;
        if sesion
            .configurar(
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
            )
            .is_err()
        {
            sesion.configurar(
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
            )?;
        }
        revisar(unsafe { WinHttpSetTimeouts(sesion.0, 2_000, 2_000, 2_000, 2_000) })?;
        let conexion =
            HttpHandle::nuevo(unsafe { WinHttpConnect(sesion.0, wide(host).as_ptr(), puerto, 0) })?;
        Ok(Self {
            conexion,
            _sesion: sesion,
        })
    }

    pub fn obtener<T: DeserializeOwned>(&self, ruta: &str, token: &str) -> Result<T, ErrorApi> {
        self.json("GET", ruta, Some(token), None)
    }

    pub fn enviar<T: DeserializeOwned>(
        &self,
        ruta: &str,
        token: Option<&str>,
        datos: Value,
    ) -> Result<T, ErrorApi> {
        self.json("POST", ruta, token, Some(datos))
    }

    pub fn actualizar<T: DeserializeOwned>(
        &self,
        ruta: &str,
        token: &str,
        datos: Value,
    ) -> Result<T, ErrorApi> {
        self.json("PUT", ruta, Some(token), Some(datos))
    }

    fn json<T: DeserializeOwned>(
        &self,
        metodo: &str,
        ruta: &str,
        token: Option<&str>,
        datos: Option<Value>,
    ) -> Result<T, ErrorApi> {
        let metodo = wide(metodo);
        let ruta = wide(&format!("{BASE}{ruta}"));
        // El origen se valida antes de abrir la conexion. No se permiten redirecciones.
        let solicitud = HttpHandle::nuevo(unsafe {
            WinHttpOpenRequest(
                self.conexion.0,
                metodo.as_ptr(),
                ruta.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            )
        })?;
        solicitud.configurar(
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES,
        )?;

        let mut cabeceras = String::from("Accept: application/json\r\n");
        if let Some(token) = token {
            if token.is_empty()
                || token.len() > 4096
                || !token.bytes().all(|byte| byte.is_ascii_graphic())
            {
                return Err(ErrorApi { estado: 401 });
            }
            cabeceras.push_str("Authorization: Bearer ");
            cabeceras.push_str(token);
            cabeceras.push_str("\r\n");
        }
        let cuerpo = match datos {
            Some(datos) => {
                cabeceras.push_str("Content-Type: application/json\r\n");
                serde_json::to_vec(&datos).map_err(|_| ErrorApi { estado: 500 })?
            }
            None => Vec::new(),
        };
        let cabeceras = wide(&cabeceras);
        let largo = cuerpo.len() as u32;
        revisar(unsafe {
            WinHttpSendRequest(
                solicitud.0,
                cabeceras.as_ptr(),
                u32::MAX,
                cuerpo.as_ptr().cast(),
                largo,
                largo,
                0,
            )
        })?;
        revisar(unsafe { WinHttpReceiveResponse(solicitud.0, null_mut()) })?;
        let mut estado = 0u32;
        let mut tamano = 4u32;
        revisar(unsafe {
            WinHttpQueryHeaders(
                solicitud.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut estado as *mut u32).cast(),
                &mut tamano,
                null_mut(),
            )
        })?;
        if !(200..300).contains(&estado) {
            return Err(ErrorApi {
                estado: estado as u16,
            });
        }
        if estado == 204 {
            return serde_json::from_slice(b"null").map_err(|_| ErrorApi { estado: 502 });
        }
        let mut respuesta = Vec::new();
        let mut bloque = [0u8; 4096];
        loop {
            let mut leidos = 0u32;
            revisar(unsafe {
                WinHttpReadData(
                    solicitud.0,
                    bloque.as_mut_ptr().cast(),
                    bloque.len() as u32,
                    &mut leidos,
                )
            })?;
            if leidos == 0 {
                break;
            }
            if respuesta.len() + leidos as usize > MAXIMA_RESPUESTA {
                return Err(ErrorApi { estado: 502 });
            }
            respuesta.extend_from_slice(&bloque[..leidos as usize]);
        }
        serde_json::from_slice(&respuesta).map_err(|_| ErrorApi { estado: 502 })
    }
}

fn analizar_origen(url: &str) -> io::Result<(&str, u16)> {
    let invalido = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Indica un origen HTTPS sin ruta. Ejemplo: https://trazalab.ejemplo",
        )
    };
    let autoridad = url.strip_prefix("https://").ok_or_else(invalido)?;
    let autoridad = autoridad.strip_suffix('/').unwrap_or(autoridad);
    let (host, puerto) = match autoridad.split_once(':') {
        Some((host, puerto)) => (host, puerto.parse::<u16>().map_err(|_| invalido())?),
        None => (autoridad, 443),
    };
    if puerto == 0
        || host.len() > 253
        || host.split('.').any(|parte| {
            parte.is_empty()
                || parte.len() > 63
                || parte.starts_with('-')
                || parte.ends_with('-')
                || !parte
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(invalido());
    }
    Ok((host, puerto))
}

pub fn wide(texto: &str) -> Vec<u16> {
    texto.encode_utf16().chain(Some(0)).collect()
}

pub fn revisar(resultado: i32) -> io::Result<()> {
    if resultado == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::analizar_origen;

    #[test]
    fn solo_permite_origen_https_con_host_y_puerto() {
        assert_eq!(
            analizar_origen("https://trazalab.example/").unwrap(),
            ("trazalab.example", 443)
        );
        assert_eq!(
            analizar_origen("https://127.0.0.1:8443").unwrap(),
            ("127.0.0.1", 8443)
        );
        for url in [
            "http://trazalab.example",
            "https://trazalab.example/a",
            "https://otro@trazalab.example",
            "https://trazalab.example\n",
            "https://trazalab.example:0",
        ] {
            assert!(analizar_origen(url).is_err(), "{url}");
        }
    }
}
