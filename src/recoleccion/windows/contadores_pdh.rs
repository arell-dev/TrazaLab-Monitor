use std::mem::{size_of, zeroed};
use std::ptr;
use std::slice;

use windows_sys::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_HCOUNTER, PDH_HQUERY,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW,
};

use crate::datos::Metrica;

const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_CSTATUS_VALID_DATA: u32 = 0;
const PDH_CSTATUS_NEW_DATA: u32 = 1;
const PDH_MORE_DATA: u32 = 0x8000_07D2;

pub struct LecturasPdh {
    pub cpu_equipo_porcentaje: Metrica<f64>,
    pub gpu_equipo_porcentaje: Metrica<f64>,
    pub gpu_agente_porcentaje: Metrica<f64>,
    pub lectura_disco_bytes_por_segundo: Metrica<f64>,
    pub escritura_disco_bytes_por_segundo: Metrica<f64>,
}

pub struct ContadoresPdh {
    consulta: Option<PDH_HQUERY>,
    cpu_equipo: Option<PDH_HCOUNTER>,
    gpu: Option<PDH_HCOUNTER>,
    lectura_disco: Option<PDH_HCOUNTER>,
    escritura_disco: Option<PDH_HCOUNTER>,
}

impl ContadoresPdh {
    pub fn nuevo() -> Self {
        let consulta = abrir_consulta();
        let cpu_equipo =
            agregar_contador(consulta, r"\Processor Information(_Total)\% Processor Time");
        let gpu = agregar_contador(consulta, r"\GPU Engine(*)\Utilization Percentage");
        let lectura_disco =
            agregar_contador(consulta, r"\PhysicalDisk(_Total)\Disk Read Bytes/sec");
        let escritura_disco =
            agregar_contador(consulta, r"\PhysicalDisk(_Total)\Disk Write Bytes/sec");

        if let Some(consulta) = consulta {
            unsafe {
                PdhCollectQueryData(consulta);
            }
        }

        Self {
            consulta,
            cpu_equipo,
            gpu,
            lectura_disco,
            escritura_disco,
        }
    }

    pub fn leer(&self, pid_agente: u32) -> LecturasPdh {
        if let Some(consulta) = self.consulta {
            unsafe {
                PdhCollectQueryData(consulta);
            }
        }

        let (gpu_equipo_porcentaje, gpu_agente_porcentaje) = leer_gpu(self.gpu, pid_agente);

        LecturasPdh {
            cpu_equipo_porcentaje: leer_metrica(self.cpu_equipo),
            gpu_equipo_porcentaje,
            gpu_agente_porcentaje,
            lectura_disco_bytes_por_segundo: leer_metrica(self.lectura_disco),
            escritura_disco_bytes_por_segundo: leer_metrica(self.escritura_disco),
        }
    }
}

impl Drop for ContadoresPdh {
    fn drop(&mut self) {
        if let Some(consulta) = self.consulta {
            unsafe {
                PdhCloseQuery(consulta);
            }
        }
    }
}

fn abrir_consulta() -> Option<PDH_HQUERY> {
    let mut consulta: PDH_HQUERY = ptr::null_mut();
    let resultado = unsafe { PdhOpenQueryW(ptr::null(), 0, &mut consulta) };

    (resultado == 0).then_some(consulta)
}

fn agregar_contador(consulta: Option<PDH_HQUERY>, ruta: &str) -> Option<PDH_HCOUNTER> {
    let consulta = consulta?;
    let ruta_nula = ruta.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let mut contador: PDH_HCOUNTER = ptr::null_mut();
    let resultado =
        unsafe { PdhAddEnglishCounterW(consulta, ruta_nula.as_ptr(), 0, &mut contador) };

    (resultado == 0).then_some(contador)
}

fn leer_metrica(contador: Option<PDH_HCOUNTER>) -> Metrica<f64> {
    match contador {
        Some(contador) => leer_valor(contador)
            .map(Metrica::disponible)
            .unwrap_or_else(Metrica::calculando),
        None => Metrica::no_disponible(),
    }
}

fn leer_valor(contador: PDH_HCOUNTER) -> Option<f64> {
    let mut tipo_valor = 0;
    let mut valor: PDH_FMT_COUNTERVALUE = unsafe { zeroed() };
    let resultado = unsafe {
        PdhGetFormattedCounterValue(contador, PDH_FMT_DOUBLE, &mut tipo_valor, &mut valor)
    };

    if resultado != 0 || !estado_valido(valor.CStatus) {
        return None;
    }

    let valor = unsafe { valor.Anonymous.doubleValue };
    valor.is_finite().then_some(valor.max(0.0))
}

fn leer_gpu(contador: Option<PDH_HCOUNTER>, pid_agente: u32) -> (Metrica<f64>, Metrica<f64>) {
    let Some(contador) = contador else {
        return (Metrica::no_disponible(), Metrica::no_disponible());
    };
    let Some(valores) = leer_contadores_multiples(contador) else {
        return (Metrica::calculando(), Metrica::calculando());
    };
    if valores.is_empty() {
        return (Metrica::no_disponible(), Metrica::no_disponible());
    }

    let mut gpu_equipo = 0.0_f64;
    let mut gpu_agente = 0.0_f64;
    let prefijo_pid = format!("pid_{pid_agente}_");

    for (instancia, uso) in &valores {
        gpu_equipo = gpu_equipo.max(*uso);
        if instancia.starts_with(&prefijo_pid) {
            gpu_agente = gpu_agente.max(*uso);
        }
    }

    (
        Metrica::disponible(gpu_equipo),
        Metrica::disponible(gpu_agente),
    )
}

fn leer_contadores_multiples(contador: PDH_HCOUNTER) -> Option<Vec<(String, f64)>> {
    let mut bytes_necesarios = 0_u32;
    let mut cantidad = 0_u32;
    let resultado = unsafe {
        PdhGetFormattedCounterArrayW(
            contador,
            PDH_FMT_DOUBLE,
            &mut bytes_necesarios,
            &mut cantidad,
            ptr::null_mut(),
        )
    };

    if resultado != PDH_MORE_DATA && resultado != 0 {
        return None;
    }
    if bytes_necesarios == 0 || cantidad == 0 {
        return Some(Vec::new());
    }

    let cantidad_palabras = (bytes_necesarios as usize).div_ceil(size_of::<u64>());
    let mut buffer = vec![0_u64; cantidad_palabras];
    let resultado = unsafe {
        PdhGetFormattedCounterArrayW(
            contador,
            PDH_FMT_DOUBLE,
            &mut bytes_necesarios,
            &mut cantidad,
            buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
        )
    };

    if resultado != 0 || cantidad == 0 {
        return Some(Vec::new());
    }

    let elementos = unsafe {
        slice::from_raw_parts(
            buffer.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
            cantidad as usize,
        )
    };
    let mut lecturas = Vec::with_capacity(elementos.len());

    for elemento in elementos {
        if !estado_valido(elemento.FmtValue.CStatus) {
            continue;
        }

        let nombre = unsafe { leer_nombre_instancia(elemento.szName) }?;
        let valor = unsafe { elemento.FmtValue.Anonymous.doubleValue };
        if valor.is_finite() {
            lecturas.push((nombre, valor.max(0.0)));
        }
    }

    Some(lecturas)
}

fn estado_valido(estado: u32) -> bool {
    estado == PDH_CSTATUS_VALID_DATA || estado == PDH_CSTATUS_NEW_DATA
}

unsafe fn leer_nombre_instancia(nombre: *mut u16) -> Option<String> {
    if nombre.is_null() {
        return None;
    }

    let mut longitud = 0;
    while unsafe { *nombre.add(longitud) } != 0 {
        longitud += 1;
        if longitud >= 512 {
            return None;
        }
    }

    Some(String::from_utf16_lossy(unsafe {
        slice::from_raw_parts(nombre, longitud)
    }))
}
