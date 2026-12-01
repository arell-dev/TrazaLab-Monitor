//! Cierre automático de los recursos del kernel que posee el monitor.

use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

pub struct Handle(HANDLE);

impl Handle {
    pub fn nuevo(valor: HANDLE) -> io::Result<Self> {
        if valor.is_null() || valor == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(valor))
    }

    pub fn evento() -> io::Result<Self> {
        // Evento anonimo con reinicio manual y sin herencia.
        Self::nuevo(unsafe { CreateEventW(null(), 1, 0, null_mut()) })
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }

    pub fn activar(&self) {
        // El handle del evento permanece abierto durante la llamada.
        unsafe { SetEvent(self.0) };
    }
}

// Los objetos del kernel pueden esperarse y senalizarse desde otros hilos.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // Este wrapper es el unico propietario del handle.
        unsafe { CloseHandle(self.0) };
    }
}
