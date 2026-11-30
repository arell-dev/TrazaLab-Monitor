use std::mem::size_of;

use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};

use crate::datos::Memoria;

pub struct SistemaWindows {
    nombre: String,
    procesadores_logicos: u32,
}

pub struct LecturasSistema {
    pub nombre: String,
    pub procesadores_logicos: u32,
    pub memoria: Option<Memoria>,
}

impl SistemaWindows {
    pub fn nuevo() -> Self {
        Self {
            nombre: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".to_owned()),
            procesadores_logicos: unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1),
        }
    }

    pub fn leer(&self) -> LecturasSistema {
        LecturasSistema {
            nombre: self.nombre.clone(),
            procesadores_logicos: self.procesadores_logicos,
            memoria: leer_memoria_total(),
        }
    }
}

fn leer_memoria_total() -> Option<Memoria> {
    let mut estado = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };

    if unsafe { GlobalMemoryStatusEx(&mut estado) } == 0 || estado.ullTotalPhys == 0 {
        return None;
    }

    let usada_bytes = estado.ullTotalPhys.saturating_sub(estado.ullAvailPhys);
    Some(Memoria {
        usada_bytes,
        total_bytes: estado.ullTotalPhys,
        uso_porcentaje: usada_bytes as f64 / estado.ullTotalPhys as f64 * 100.0,
    })
}
