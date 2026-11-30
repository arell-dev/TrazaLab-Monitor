mod contadores_pdh;
mod proceso;
mod red;
mod sistema;

use std::time::SystemTime;

use crate::datos::{ActividadBytes, DatosEquipo, Metrica, Muestra};
use crate::recoleccion::Recolector;

use self::contadores_pdh::{ContadoresPdh, LecturasPdh};
use self::proceso::ProcesoWindows;
use self::red::{ContadorRed, LecturasRed};
use self::sistema::{LecturasSistema, SistemaWindows};

pub struct RecolectorWindows {
    contadores: ContadoresPdh,
    proceso: ProcesoWindows,
    red: ContadorRed,
    sistema: SistemaWindows,
}

impl RecolectorWindows {
    pub fn nuevo() -> Self {
        Self {
            contadores: ContadoresPdh::nuevo(),
            proceso: ProcesoWindows::nuevo(),
            red: ContadorRed::default(),
            sistema: SistemaWindows::nuevo(),
        }
    }
}

impl Default for RecolectorWindows {
    fn default() -> Self {
        Self::nuevo()
    }
}

impl Recolector for RecolectorWindows {
    fn nueva_muestra(&mut self) -> Muestra {
        let lecturas_pdh = self.contadores.leer(self.proceso.pid());
        let lecturas_red = self.red.leer();
        let lecturas_sistema = self.sistema.leer();
        let agente = self.proceso.leer(
            lecturas_pdh.gpu_agente_porcentaje.clone(),
            lecturas_sistema.procesadores_logicos,
        );
        let equipo = datos_equipo(lecturas_sistema, lecturas_pdh, lecturas_red);

        Muestra {
            observada_en_unix_ms: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|duracion| duracion.as_millis())
                .unwrap_or_default(),
            equipo,
            agente,
        }
    }
}

fn datos_equipo(sistema: LecturasSistema, pdh: LecturasPdh, red: LecturasRed) -> DatosEquipo {
    DatosEquipo {
        nombre: sistema.nombre,
        sistema_operativo: std::env::consts::OS.to_owned(),
        arquitectura: std::env::consts::ARCH.to_owned(),
        procesadores_logicos: sistema.procesadores_logicos,
        cpu_porcentaje: pdh.cpu_equipo_porcentaje,
        gpu_porcentaje: pdh.gpu_equipo_porcentaje,
        memoria: sistema
            .memoria
            .map(Metrica::disponible)
            .unwrap_or_else(Metrica::no_disponible),
        disco: ActividadBytes {
            lectura_bytes_por_segundo: pdh.lectura_disco_bytes_por_segundo,
            escritura_bytes_por_segundo: pdh.escritura_disco_bytes_por_segundo,
        },
        red: ActividadBytes {
            lectura_bytes_por_segundo: red.recibidos_bytes_por_segundo,
            escritura_bytes_por_segundo: red.enviados_bytes_por_segundo,
        },
    }
}
