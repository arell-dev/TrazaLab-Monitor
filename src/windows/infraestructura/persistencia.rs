use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    CryptUnprotectData,
};
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

use super::api::revisar;
use crate::windows::protocolo::{Equipo, Evento, ahora_ms};

const MAX_EVENTOS: usize = 1024;
const MAX_EVENTO_BYTES: u64 = 48 * 1024;
const MAX_COLA_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ARCHIVO_PRIVADO: u64 = 64 * 1024;

#[derive(Deserialize, Serialize)]
pub struct Configuracion {
    pub origen: String,
    pub instalacion_id: Uuid,
    pub token: String,
    pub perfil_compartido: bool,
    pub equipo: Equipo,
}

pub fn ruta_datos() -> io::Result<PathBuf> {
    ruta_windows("ProgramData")
}

pub fn ruta_perfil() -> io::Result<PathBuf> {
    ruta_windows("LOCALAPPDATA")
}

fn ruta_windows(variable: &str) -> io::Result<PathBuf> {
    std::env::var_os(variable)
        .map(|base| PathBuf::from(base).join("TrazaLabMonitor"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("Windows no expuso {variable}."),
            )
        })
}

pub fn leer_secreto<T: DeserializeOwned>(ruta: &Path) -> io::Result<T> {
    let mut bytes = leer_archivo(ruta, MAX_ARCHIVO_PRIVADO)?;
    let mut claro = dpapi(&mut bytes, false, false)?;
    let datos = serde_json::from_slice(&claro).map_err(io::Error::other);
    claro.fill(0);
    datos
}

pub fn guardar_secreto(ruta: &Path, datos: &impl Serialize, equipo: bool) -> io::Result<()> {
    let mut claro = serde_json::to_vec(datos).map_err(io::Error::other)?;
    let opaco = dpapi(&mut claro, true, equipo);
    claro.fill(0);
    reemplazar(ruta, &opaco?)
}

fn dpapi(bytes: &mut [u8], proteger: bool, equipo: bool) -> io::Result<Vec<u8>> {
    let entrada = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    };
    let mut salida = CRYPT_INTEGER_BLOB::default();
    let mut opciones = CRYPTPROTECT_UI_FORBIDDEN;
    if equipo {
        opciones |= CRYPTPROTECT_LOCAL_MACHINE;
    }
    // DPAPI asigna el buffer en memoria local; se copia y libera antes de devolver.
    unsafe {
        let resultado = if proteger {
            CryptProtectData(
                &entrada,
                null(),
                null(),
                null_mut(),
                null(),
                opciones,
                &mut salida,
            )
        } else {
            CryptUnprotectData(
                &entrada,
                null_mut(),
                null(),
                null_mut(),
                null(),
                opciones,
                &mut salida,
            )
        };
        revisar(resultado)?;
        let origen = std::slice::from_raw_parts_mut(salida.pbData, salida.cbData as usize);
        let datos = origen.to_vec();
        origen.fill(0);
        LocalFree(salida.pbData.cast());
        Ok(datos)
    }
}

fn leer_archivo(ruta: &Path, limite: u64) -> io::Result<Vec<u8>> {
    let mut datos = Vec::new();
    File::open(ruta)?.take(limite + 1).read_to_end(&mut datos)?;
    if datos.len() as u64 > limite {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "El archivo excede el limite permitido.",
        ));
    }
    Ok(datos)
}

pub fn reemplazar(ruta: &Path, datos: &[u8]) -> io::Result<()> {
    let nombre = ruta.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let directorio = ruta
        .parent()
        .filter(|padre| !padre.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // La ruta extendida de Windows conserva el reemplazo atómico en directorios largos.
    let ruta = directorio.canonicalize()?.join(nombre);
    let temporal = ruta.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let resultado = (|| {
        let mut archivo = File::create_new(&temporal)?;
        archivo.write_all(datos)?;
        archivo.sync_all()?;
        drop(archivo);
        let ruta_w = ruta_wide(ruta.as_os_str());
        let temporal_w = ruta_wide(temporal.as_os_str());
        // Ambas cadenas terminadas en NUL viven hasta el final de la llamada.
        revisar(unsafe {
            MoveFileExW(
                temporal_w.as_ptr(),
                ruta_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        })
    })();
    if resultado.is_err() {
        let _ = fs::remove_file(temporal);
    }
    resultado
}

fn ruta_wide(ruta: &OsStr) -> Vec<u16> {
    ruta.encode_wide().chain(Some(0)).collect()
}

struct Entrada {
    id: Uuid,
    archivo: PathBuf,
    bytes: u64,
}

pub struct Cola {
    directorio: PathBuf,
    entradas: VecDeque<Entrada>,
    bytes: u64,
    descartados: u64,
}

impl Cola {
    pub fn abrir(directorio: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&directorio)?;
        let mut rutas = fs::read_dir(&directorio)?.collect::<Result<Vec<_>, _>>()?;
        rutas.sort_unstable_by_key(|entrada| entrada.file_name());
        let mut cola = Self {
            descartados: fs::read_to_string(directorio.join("descartados"))
                .ok()
                .and_then(|texto| texto.parse().ok())
                .unwrap_or(0),
            directorio,
            entradas: VecDeque::new(),
            bytes: 0,
        };
        for entrada in rutas {
            let archivo = entrada.path();
            if !entrada.file_type()?.is_file() {
                continue;
            }
            if archivo.extension().is_some_and(|ext| ext == "tmp") {
                fs::remove_file(&archivo)?;
            }
            if let Some(id) = archivo
                .file_stem()
                .and_then(OsStr::to_str)
                .and_then(|nombre| nombre.split_once('-'))
                .and_then(|(_, id)| Uuid::parse_str(id).ok())
                .filter(|_| archivo.extension().is_some_and(|ext| ext == "json"))
            {
                let bytes = entrada.metadata()?.len();
                cola.bytes += bytes;
                cola.entradas.push_back(Entrada { id, archivo, bytes });
            }
        }
        cola.acotar()?;
        Ok(cola)
    }

    pub fn agregar(&mut self, evento: &Evento) -> io::Result<()> {
        if self.entradas.iter().any(|entrada| entrada.id == evento.id) {
            return Ok(());
        }
        let datos = serde_json::to_vec(evento).map_err(io::Error::other)?;
        let bytes = datos.len() as u64;
        if bytes > MAX_EVENTO_BYTES {
            return self.anotar_descarte();
        }
        let archivo = self
            .directorio
            .join(format!("{:016}-{}.json", ahora_ms(), evento.id));
        reemplazar(&archivo, &datos)?;
        self.entradas.push_back(Entrada {
            id: evento.id,
            archivo,
            bytes,
        });
        self.bytes += bytes;
        self.acotar()
    }

    pub fn lote(&mut self, maximo: usize) -> io::Result<Vec<Evento>> {
        let mut lote = Vec::new();
        let mut corruptos = Vec::new();
        for entrada in self.entradas.iter().take(maximo) {
            let datos = leer_archivo(&entrada.archivo, MAX_EVENTO_BYTES)?;
            match serde_json::from_slice::<Evento>(&datos) {
                Ok(evento) if evento.id == entrada.id => lote.push(evento),
                _ => corruptos.push(entrada.id),
            }
        }
        for id in corruptos {
            self.anotar_descarte()?;
            self.confirmar(&[id])?;
        }
        Ok(lote)
    }

    pub fn confirmar(&mut self, ids: &[Uuid]) -> io::Result<()> {
        let mut indice = 0;
        while indice < self.entradas.len() {
            if ids.contains(&self.entradas[indice].id) {
                self.quitar(indice)?;
            } else {
                indice += 1;
            }
        }
        Ok(())
    }

    pub fn estado(&self) -> (usize, u64) {
        (self.entradas.len(), self.descartados)
    }

    fn acotar(&mut self) -> io::Result<()> {
        while self.entradas.len() > MAX_EVENTOS || self.bytes > MAX_COLA_BYTES {
            self.anotar_descarte()?;
            self.quitar(0)?;
        }
        Ok(())
    }

    fn quitar(&mut self, indice: usize) -> io::Result<()> {
        let entrada = &self.entradas[indice];
        match fs::remove_file(&entrada.archivo) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.bytes -= entrada.bytes;
        self.entradas.remove(indice);
        Ok(())
    }

    pub fn anotar_descarte(&mut self) -> io::Result<()> {
        self.anotar_descartes(1)
    }

    pub fn anotar_descartes(&mut self, cantidad: u64) -> io::Result<()> {
        self.descartados = self.descartados.saturating_add(cantidad);
        reemplazar(
            &self.directorio.join("descartados"),
            self.descartados.to_string().as_bytes(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Cola, Uuid, fs, guardar_secreto, leer_secreto};
    use crate::windows::protocolo::{Evento, TipoEvento};
    use serde_json::json;

    #[test]
    fn conserva_eventos_hasta_confirmar_su_identidad_incluso_despues_de_reiniciar() {
        let base = std::env::temp_dir().join(format!("trazalab-{}", Uuid::new_v4()));
        let directorio = base.join("a".repeat(110));
        let ruta = directorio.join("b".repeat(110));
        let primero = Evento::nuevo(TipoEvento::Inicio, "Windows", 1000, json!({}));
        let segundo = Evento::nuevo(TipoEvento::Apagado, "Windows", 2000, json!({}));
        let mut cola = Cola::abrir(ruta.clone()).unwrap();
        cola.agregar(&primero).unwrap();
        cola.agregar(&primero).unwrap();
        cola.agregar(&segundo).unwrap();
        assert_eq!(cola.estado(), (2, 0));
        drop(cola);
        let mut recuperada = Cola::abrir(ruta.clone()).unwrap();
        recuperada.confirmar(&[primero.id]).unwrap();
        let lote = recuperada.lote(10).unwrap();
        assert_eq!(lote.len(), 1);
        assert_eq!(lote[0].id, segundo.id);
        recuperada.confirmar(&[segundo.id]).unwrap();
        assert_eq!(recuperada.estado(), (0, 0));
        fs::remove_dir(ruta).unwrap();
        fs::remove_dir(directorio).unwrap();
        fs::remove_dir(base).unwrap();
    }

    #[test]
    fn puede_recuperar_un_secreto_dpapi_de_la_misma_cuenta() {
        let ruta = std::env::temp_dir().join(format!("trazalab-{}.bin", Uuid::new_v4()));
        let secreto = "credencial de prueba";
        guardar_secreto(&ruta, &secreto, false).unwrap();
        let archivo = fs::read(&ruta).unwrap();
        assert!(
            !archivo
                .windows(secreto.len())
                .any(|bytes| bytes == secreto.as_bytes())
        );
        assert_eq!(leer_secreto::<String>(&ruta).unwrap(), secreto);
        fs::remove_file(ruta).unwrap();
    }
}
