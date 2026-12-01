use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventario {
    pub serie_detectada: Option<String>,
    pub estado: EstadoLectura,
    pub componentes: Vec<ComponenteFisico>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoLectura {
    Disponible,
    Parcial,
    #[default]
    NoDisponible,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponenteFisico {
    pub identificador: String,
    pub tipo: String,
    pub nombre: Option<String>,
    pub fabricante: Option<String>,
    pub modelo: Option<String>,
    pub numero_serie: Option<String>,
    pub numero_pieza: Option<String>,
    pub capacidad_bytes: Option<u64>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Equipo {
    pub id: i32,
    pub codigo_qr: String,
    pub serie: Option<String>,
    pub marca: Option<String>,
    pub modelo: Option<String>,
    pub sede: Option<String>,
    pub edificio: Option<String>,
    pub piso: Option<Value>,
    pub aula: Option<String>,
    pub ultima_comunicacion: Option<String>,
    pub conectividad: Option<String>,
    pub energia: Option<String>,
    pub mantenimiento_activo: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instalacion {
    pub token: String,
    pub instalacion_id: Uuid,
    pub equipo: Equipo,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sesion {
    pub token: String,
    pub renovacion: String,
    pub revocacion: Option<String>,
    pub expira_en: u64,
    pub correo: String,
    pub rol: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evento {
    pub id: Uuid,
    pub tipo: TipoEvento,
    pub fuente: String,
    pub observado_utc: String,
    pub datos: Value,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TipoEvento {
    Inventario,
    PnpConectado,
    PnpDesconectado,
    Windows,
    Inicio,
    Apagado,
}

impl Evento {
    pub fn nuevo(tipo: TipoEvento, fuente: &str, fecha_ms: u64, datos: Value) -> Self {
        Self {
            id: Uuid::new_v4(),
            tipo,
            fuente: fuente.to_owned(),
            observado_utc: fecha_iso(fecha_ms),
            datos,
        }
    }
}

pub fn hash_estable(valor: &str) -> u64 {
    valor
        .as_bytes()
        .iter()
        .fold(0xcbf29ce484222325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        })
}

pub fn ahora_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};

    let ahora = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    ahora.as_millis() as u64
}

pub fn fecha_iso(milisegundos: u64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::FileTimeToSystemTime;

    let ticks = milisegundos
        .saturating_mul(10_000)
        .saturating_add(116_444_736_000_000_000);
    let archivo = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut fecha = SYSTEMTIME::default();
    // Ambos punteros describen estructuras Win32 inicializadas.
    unsafe { FileTimeToSystemTime(&archivo, &mut fecha) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        fecha.wYear,
        fecha.wMonth,
        fecha.wDay,
        fecha.wHour,
        fecha.wMinute,
        fecha.wSecond,
        fecha.wMilliseconds
    )
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "accion", rename_all = "snake_case")]
pub enum Solicitud {
    Informacion,
    Entrar { correo: String, codigo: String },
    Renovar { renovacion: String },
    Cerrar { revocacion: String },
    Resumen { token: String },
    Componentes { token: String, actualizar: bool },
    Eventos { token: String },
    Conexion { token: String },
    Mantenimiento { token: String, activo: bool },
}

#[derive(Deserialize, Serialize)]
pub struct Informacion {
    pub instalacion_id: Uuid,
    pub perfil_compartido: bool,
}

#[derive(Default, Deserialize, Serialize)]
pub struct Resumen {
    pub equipo: Equipo,
    pub serie_detectada: Option<String>,
    pub cpu_porcentaje: Option<f64>,
    pub ram_bytes: Option<usize>,
    pub pendientes: usize,
    pub descartados: u64,
    pub error_coleccion: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Conexion {
    pub equipo: Equipo,
    pub milisegundos: u128,
}

#[derive(Deserialize, Serialize)]
pub struct Respuesta {
    pub estado: u16,
    pub datos: Value,
}

#[cfg(test)]
mod tests {
    use super::{Evento, TipoEvento, fecha_iso};
    use serde_json::json;

    #[test]
    fn serializa_fechas_y_eventos_segun_contrato() {
        assert_eq!(fecha_iso(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
        let evento = Evento::nuevo(TipoEvento::PnpConectado, "PnP", 0, json!({}));
        let cuerpo = serde_json::to_value(&evento).unwrap();
        assert_eq!(cuerpo["tipo"], "PNP_CONECTADO");
        assert_eq!(cuerpo["observadoUtc"], "1970-01-01T00:00:00.000Z");
    }
}
