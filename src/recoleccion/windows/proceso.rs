use std::mem::size_of;
use std::time::Instant;

use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS,
};

use crate::datos::{DatosAgente, Metrica};

#[derive(Default)]
struct ContadorAnterior {
    instante: Option<Instant>,
    valor: Option<u64>,
}

#[derive(Default)]
struct LecturasPrevias {
    cpu: ContadorAnterior,
    lectura: ContadorAnterior,
    escritura: ContadorAnterior,
}

pub struct ProcesoWindows {
    pid: u32,
    anteriores: LecturasPrevias,
}

impl ProcesoWindows {
    pub fn nuevo() -> Self {
        Self {
            pid: unsafe { GetCurrentProcessId() },
            anteriores: LecturasPrevias::default(),
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn leer(&mut self, gpu_porcentaje: Metrica<f64>, procesadores_logicos: u32) -> DatosAgente {
        let proceso = unsafe { GetCurrentProcess() };
        let ahora = Instant::now();
        let ticks_cpu = leer_tiempo_cpu(proceso);
        let (bytes_lectura, bytes_escritura) = leer_bytes_io(proceso);
        let cpu_porcentaje = calcular_cpu_porcentaje(
            ahora,
            ticks_cpu,
            procesadores_logicos,
            &mut self.anteriores.cpu,
        );
        let lectura_por_segundo =
            calcular_tasa_bytes(ahora, bytes_lectura, &mut self.anteriores.lectura);
        let escritura_por_segundo =
            calcular_tasa_bytes(ahora, bytes_escritura, &mut self.anteriores.escritura);

        DatosAgente {
            pid: self.pid,
            cpu_porcentaje: cpu_porcentaje
                .map(|valor| Metrica::disponible(valor.clamp(0.0, 100.0)))
                .unwrap_or_else(Metrica::calculando),
            gpu_porcentaje,
            memoria_residente_bytes: leer_memoria_residente(proceso)
                .map(Metrica::disponible)
                .unwrap_or_else(Metrica::no_disponible),
            lectura_bytes_por_segundo: lectura_por_segundo
                .map(Metrica::disponible)
                .unwrap_or_else(Metrica::calculando),
            escritura_bytes_por_segundo: escritura_por_segundo
                .map(Metrica::disponible)
                .unwrap_or_else(Metrica::calculando),
        }
    }
}

fn leer_tiempo_cpu(proceso: HANDLE) -> Option<u64> {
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

    (exito != 0).then(|| convertir_filetime(nucleo).saturating_add(convertir_filetime(usuario)))
}

fn leer_bytes_io(proceso: HANDLE) -> (Option<u64>, Option<u64>) {
    let mut contadores = IO_COUNTERS::default();
    if unsafe { GetProcessIoCounters(proceso, &mut contadores) } == 0 {
        return (None, None);
    }

    (
        Some(contadores.ReadTransferCount),
        Some(contadores.WriteTransferCount),
    )
}

fn leer_memoria_residente(proceso: HANDLE) -> Option<u64> {
    let mut contadores = PROCESS_MEMORY_COUNTERS::default();
    let tamanio = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    contadores.cb = tamanio;

    if unsafe { GetProcessMemoryInfo(proceso, &mut contadores, tamanio) } == 0 {
        return None;
    }

    Some(contadores.WorkingSetSize as u64)
}

fn calcular_cpu_porcentaje(
    instante: Instant,
    ticks_cpu: Option<u64>,
    procesadores_logicos: u32,
    anterior: &mut ContadorAnterior,
) -> Option<f64> {
    let porcentaje = match (anterior.instante, anterior.valor, ticks_cpu) {
        (Some(instante_anterior), Some(ticks_anteriores), Some(ticks_actuales))
            if ticks_actuales >= ticks_anteriores =>
        {
            let duracion = instante.saturating_duration_since(instante_anterior);
            let segundos_cpu = (ticks_actuales - ticks_anteriores) as f64 / 10_000_000.0;
            (duracion.as_secs_f64() >= 0.25).then(|| {
                segundos_cpu / duracion.as_secs_f64() / f64::from(procesadores_logicos.max(1))
                    * 100.0
            })
        }
        _ => None,
    };

    anterior.instante = Some(instante);
    anterior.valor = ticks_cpu;
    porcentaje
}

fn calcular_tasa_bytes(
    instante: Instant,
    total_bytes: Option<u64>,
    anterior: &mut ContadorAnterior,
) -> Option<f64> {
    let tasa = match (anterior.instante, anterior.valor, total_bytes) {
        (Some(instante_anterior), Some(bytes_anteriores), Some(bytes_actuales))
            if bytes_actuales >= bytes_anteriores =>
        {
            let duracion = instante.saturating_duration_since(instante_anterior);
            (duracion.as_secs_f64() >= 0.25)
                .then(|| (bytes_actuales - bytes_anteriores) as f64 / duracion.as_secs_f64())
        }
        _ => None,
    };

    anterior.instante = Some(instante);
    anterior.valor = total_bytes;
    tasa
}

fn convertir_filetime(filetime: FILETIME) -> u64 {
    (u64::from(filetime.dwHighDateTime) << 32) | u64::from(filetime.dwLowDateTime)
}

#[cfg(test)]
mod tests {
    use super::{ContadorAnterior, calcular_cpu_porcentaje, calcular_tasa_bytes};
    use std::time::{Duration, Instant};

    #[test]
    fn calcula_cpu_normalizada_sobre_capacidad_del_equipo() {
        let ahora = Instant::now();
        let mut anterior = ContadorAnterior {
            instante: Some(ahora - Duration::from_secs(5)),
            valor: Some(0),
        };

        let porcentaje = calcular_cpu_porcentaje(ahora, Some(250_000), 4, &mut anterior);

        assert!((porcentaje.expect("El uso debe estar disponible") - 0.125).abs() < 0.001);
    }

    #[test]
    fn calcula_io_en_bytes_por_segundo() {
        let ahora = Instant::now();
        let mut anterior = ContadorAnterior {
            instante: Some(ahora - Duration::from_secs(5)),
            valor: Some(1000),
        };

        let tasa = calcular_tasa_bytes(ahora, Some(6000), &mut anterior);

        assert!((tasa.expect("La tasa debe estar disponible") - 1000.0).abs() < 0.001);
    }
}
