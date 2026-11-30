use serde::Serialize;

use super::Metrica;

#[derive(Clone, Debug, Serialize)]
pub struct Muestra {
    pub observada_en_unix_ms: u128,
    pub equipo: DatosEquipo,
    pub agente: DatosAgente,
}

#[derive(Clone, Debug, Serialize)]
pub struct DatosEquipo {
    pub nombre: String,
    pub sistema_operativo: String,
    pub arquitectura: String,
    pub procesadores_logicos: u32,
    pub cpu_porcentaje: Metrica<f64>,
    pub gpu_porcentaje: Metrica<f64>,
    pub memoria: Metrica<Memoria>,
    pub disco: ActividadBytes,
    pub red: ActividadBytes,
}

#[derive(Clone, Debug, Serialize)]
pub struct DatosAgente {
    pub pid: u32,
    pub cpu_porcentaje: Metrica<f64>,
    pub gpu_porcentaje: Metrica<f64>,
    pub memoria_residente_bytes: Metrica<u64>,
    pub lectura_bytes_por_segundo: Metrica<f64>,
    pub escritura_bytes_por_segundo: Metrica<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ActividadBytes {
    pub lectura_bytes_por_segundo: Metrica<f64>,
    pub escritura_bytes_por_segundo: Metrica<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Memoria {
    pub usada_bytes: u64,
    pub total_bytes: u64,
    pub uso_porcentaje: f64,
}
