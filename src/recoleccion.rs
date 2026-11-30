use crate::datos::Muestra;

#[cfg(target_os = "windows")]
pub mod windows;

pub trait Recolector: 'static {
    fn nueva_muestra(&mut self) -> Muestra;
}
