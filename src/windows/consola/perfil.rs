use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::windows::infraestructura::ipc::Contexto;
use crate::windows::infraestructura::persistencia::{guardar_secreto, leer_secreto};
use crate::windows::protocolo::{Sesion, Solicitud};

const MAX_REVOCACIONES: usize = 32;

#[derive(Deserialize, Serialize)]
pub struct Credencial {
    pub renovacion: String,
    pub revocacion: String,
}

pub struct Perfil {
    _bloqueo: File,
    ruta: PathBuf,
    revocaciones: PathBuf,
    compartido: bool,
}

impl Perfil {
    pub fn abrir(ruta: &Path, compartido: bool) -> io::Result<Self> {
        fs::create_dir_all(ruta)?;
        let bloqueo = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(ruta.join("consola.lock"))
            .map_err(|error| {
                if error.raw_os_error() == Some(32) {
                    return io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "Ya hay otra consola TrazaLab abierta en este perfil de Windows.",
                    );
                }
                error
            })?;
        let perfil = Self {
            _bloqueo: bloqueo,
            ruta: ruta.join("sesion.bin"),
            revocaciones: ruta.join("revocaciones.bin"),
            compartido,
        };
        if compartido && let Some(credencial) = leer_opcional::<Credencial>(&perfil.ruta)? {
            let mut pendientes = perfil.pendientes()?;
            pendientes.push(credencial.revocacion);
            perfil.guardar_pendientes(&pendientes)?;
            perfil.olvidar()?;
        }
        Ok(perfil)
    }

    pub fn compartido(&self) -> bool {
        self.compartido
    }

    pub fn leer(&self) -> io::Result<Option<Credencial>> {
        if self.compartido {
            return Ok(None);
        }
        leer_opcional(&self.ruta)
    }

    pub fn guardar(&self, sesion: &Sesion) -> io::Result<()> {
        let revocacion = sesion
            .revocacion
            .clone()
            .ok_or_else(super::sesion_incompleta)?;
        if self.compartido {
            // En cuentas Windows compartidas no se conserva ningun refresh token.
            return Ok(());
        }
        let datos = Credencial {
            renovacion: sesion.renovacion.clone(),
            revocacion,
        };
        guardar_secreto(&self.ruta, &datos, false)
    }

    pub fn olvidar(&self) -> io::Result<()> {
        quitar(&self.ruta)
    }

    pub fn revocar(&self, contexto: &Contexto, revocacion: String) -> io::Result<()> {
        let mut pendientes = self.pendientes()?;
        pendientes.push(revocacion);
        self.guardar_pendientes(&pendientes)?;
        self.enviar_revocaciones(contexto)
    }

    pub fn enviar_revocaciones(&self, contexto: &Contexto) -> io::Result<()> {
        let pendientes = self.pendientes()?;
        let mut confirmadas = 0;
        for revocacion in &pendientes {
            match contexto.consultar::<()>(Solicitud::Cerrar {
                revocacion: revocacion.clone(),
            }) {
                Ok(()) => confirmadas += 1,
                Err(error) if matches!(error.estado, 401 | 403 | 404) => confirmadas += 1,
                Err(_) => break,
            }
        }
        if confirmadas > 0 {
            self.guardar_pendientes(&pendientes[confirmadas..])?;
        }
        Ok(())
    }

    fn pendientes(&self) -> io::Result<Vec<String>> {
        Ok(leer_opcional(&self.revocaciones)?.unwrap_or_default())
    }

    fn guardar_pendientes(&self, pendientes: &[String]) -> io::Result<()> {
        if pendientes.is_empty() {
            return quitar(&self.revocaciones);
        }
        let inicio = pendientes.len().saturating_sub(MAX_REVOCACIONES);
        guardar_secreto(&self.revocaciones, &pendientes[inicio..].to_vec(), false)
    }
}

fn leer_opcional<T: serde::de::DeserializeOwned>(ruta: &Path) -> io::Result<Option<T>> {
    match leer_secreto(ruta) {
        Ok(datos) => Ok(Some(datos)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn quitar(ruta: &Path) -> io::Result<()> {
    match fs::remove_file(ruta) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}
