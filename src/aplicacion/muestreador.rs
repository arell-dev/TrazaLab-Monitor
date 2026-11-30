use std::thread;

use crate::aplicacion::estado::EstadoMuestras;
use crate::configuracion::INTERVALO_MUESTREO;
use crate::recoleccion::Recolector;

pub fn ejecutar<R: Recolector>(recolector: &mut R, estado: EstadoMuestras) {
    loop {
        thread::sleep(INTERVALO_MUESTREO);
        let muestra = recolector.nueva_muestra();

        match estado.write() {
            Ok(mut ultima) => *ultima = muestra,
            Err(envenenado) => *envenenado.into_inner() = muestra,
        }
    }
}
