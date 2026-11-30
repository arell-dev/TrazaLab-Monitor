use std::sync::{Arc, RwLock};

use crate::datos::Muestra;

pub type EstadoMuestras = Arc<RwLock<Muestra>>;

pub fn crear(muestra_inicial: Muestra) -> EstadoMuestras {
    Arc::new(RwLock::new(muestra_inicial))
}
