#[cfg(windows)]
mod windows;

pub fn iniciar() -> Result<(), String> {
    #[cfg(windows)]
    return windows::iniciar().map_err(|error| error.to_string());

    #[cfg(not(windows))]
    Err("TrazaLab Monitor requiere Windows 10 u 11.".to_owned())
}
