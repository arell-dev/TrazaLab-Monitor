pub mod estado;
pub mod muestreador;

use std::sync::Arc;
use std::thread;

use crate::configuracion::direccion_servidor;
use crate::recoleccion::Recolector;
use crate::recoleccion::windows::RecolectorWindows;
use crate::transporte::http_local;

pub fn iniciar() -> Result<(), String> {
    let servidor = http_local::escuchar(direccion_servidor())?;
    let mut recolector = RecolectorWindows::nuevo();
    let estado = estado::crear(recolector.nueva_muestra());
    let estado_servidor = Arc::clone(&estado);

    thread::Builder::new()
        .name("trazalab-servidor-local".to_owned())
        .spawn(move || {
            http_local::atender(servidor, estado_servidor);
        })
        .map_err(|error| format!("No fue posible iniciar el servidor local: {error}"))?;

    muestreador::ejecutar(&mut recolector, estado);
    Ok(())
}
