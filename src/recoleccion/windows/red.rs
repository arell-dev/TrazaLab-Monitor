use std::time::Instant;

use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
};

use crate::datos::Metrica;

#[derive(Default)]
pub struct ContadorRed {
    ultima_lectura: Option<(Instant, u64, u64)>,
}

pub struct LecturasRed {
    pub recibidos_bytes_por_segundo: Metrica<f64>,
    pub enviados_bytes_por_segundo: Metrica<f64>,
}

impl ContadorRed {
    pub fn leer(&mut self) -> LecturasRed {
        let Some((recibidos, enviados)) = leer_octetos_fisicos() else {
            self.ultima_lectura = None;
            return LecturasRed {
                recibidos_bytes_por_segundo: Metrica::no_disponible(),
                enviados_bytes_por_segundo: Metrica::no_disponible(),
            };
        };

        let ahora = Instant::now();
        let anterior = self.ultima_lectura.replace((ahora, recibidos, enviados));
        let Some((instante_previo, recibidos_previos, enviados_previos)) = anterior else {
            return LecturasRed {
                recibidos_bytes_por_segundo: Metrica::calculando(),
                enviados_bytes_por_segundo: Metrica::calculando(),
            };
        };

        let duracion = ahora.saturating_duration_since(instante_previo);
        if duracion.as_secs_f64() < 0.25
            || recibidos < recibidos_previos
            || enviados < enviados_previos
        {
            return LecturasRed {
                recibidos_bytes_por_segundo: Metrica::calculando(),
                enviados_bytes_por_segundo: Metrica::calculando(),
            };
        }

        LecturasRed {
            recibidos_bytes_por_segundo: Metrica::disponible(
                (recibidos - recibidos_previos) as f64 / duracion.as_secs_f64(),
            ),
            enviados_bytes_por_segundo: Metrica::disponible(
                (enviados - enviados_previos) as f64 / duracion.as_secs_f64(),
            ),
        }
    }
}

fn leer_octetos_fisicos() -> Option<(u64, u64)> {
    let mut tabla: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut tabla) } != 0 || tabla.is_null() {
        return None;
    }

    let fila_inicial = unsafe { std::ptr::addr_of!((*tabla).Table).cast::<MIB_IF_ROW2>() };
    let filas = unsafe { std::slice::from_raw_parts(fila_inicial, (*tabla).NumEntries as usize) };
    let mut recibidos = 0_u64;
    let mut enviados = 0_u64;

    for fila in filas {
        let es_interfaz_fisica = fila.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
        if fila.OperStatus == 1 && es_interfaz_fisica {
            recibidos = recibidos.saturating_add(fila.InOctets);
            enviados = enviados.saturating_add(fila.OutOctets);
        }
    }

    unsafe {
        FreeMibTable(tabla.cast());
    }

    Some((recibidos, enviados))
}
