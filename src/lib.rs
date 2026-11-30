pub mod aplicacion;
pub mod configuracion;
pub mod datos;
pub mod recoleccion;
pub mod transporte;

pub fn iniciar() -> Result<(), String> {
    aplicacion::iniciar()
}
