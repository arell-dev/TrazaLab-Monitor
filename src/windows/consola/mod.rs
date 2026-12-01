mod pantalla;
mod perfil;

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use pantalla::{Pantalla, Tecla};

use super::infraestructura::api::ErrorApi;
use super::infraestructura::ipc::Contexto;
use super::infraestructura::persistencia::ruta_perfil;
use super::infraestructura::recursos::Handle;
use super::protocolo::{
    Conexion, Equipo, Evento, Informacion, Inventario, Resumen, Sesion, Solicitud,
};
use perfil::Perfil;

pub fn ejecutar() -> io::Result<()> {
    abrir(Contexto::servicio(), ruta_perfil()?)
}

#[cfg(feature = "ensayo-local")]
pub fn ensayo(ruta: &std::path::Path) -> io::Result<()> {
    abrir(Contexto::ensayo(ruta)?, ruta.join("perfil-ensayo"))
}

#[cfg(feature = "ensayo-local")]
pub fn probar_ensayo(ruta: &std::path::Path) -> io::Result<()> {
    let contexto = Contexto::ensayo(ruta)?;
    let sesion = entrar(&contexto)?;
    let resumen: Resumen = contexto
        .consultar(Solicitud::Resumen {
            token: sesion.token.clone(),
        })
        .map_err(io::Error::other)?;
    let inventario: Inventario = contexto
        .consultar(Solicitud::Componentes {
            token: sesion.token.clone(),
            actualizar: false,
        })
        .map_err(io::Error::other)?;
    let eventos: Vec<Evento> = contexto
        .consultar(Solicitud::Eventos {
            token: sesion.token.clone(),
        })
        .map_err(io::Error::other)?;
    let conexion: Conexion = contexto
        .consultar(Solicitud::Conexion {
            token: sesion.token,
        })
        .map_err(io::Error::other)?;
    let revocacion = sesion.revocacion.ok_or_else(sesion_incompleta)?;
    contexto
        .consultar::<()>(Solicitud::Cerrar { revocacion })
        .map_err(io::Error::other)?;
    println!(
        "CLI OK | {} | componentes={} | eventos={} | HTTPS={} ms | RAM={:?}",
        resumen.equipo.codigo_qr,
        inventario.componentes.len(),
        eventos.len(),
        conexion.milisegundos,
        resumen.ram_bytes
    );
    Ok(())
}

fn abrir(contexto: Contexto, ruta: std::path::PathBuf) -> io::Result<()> {
    let informacion: Informacion = contexto.consultar(Solicitud::Informacion).map_err(|_| {
        io::Error::new(
            io::ErrorKind::NotConnected,
            "No esta disponible el servicio TrazaLabMonitor en esta PC.",
        )
    })?;
    let mut perfil = Perfil::abrir(
        &ruta.join(informacion.instalacion_id.to_string()),
        informacion.perfil_compartido,
    )?;
    perfil.enviar_revocaciones(&contexto)?;
    let sesion = match perfil.leer()? {
        Some(credencial) => match contexto.consultar::<Sesion>(Solicitud::Renovar {
            renovacion: credencial.renovacion,
        }) {
            Ok(mut sesion) => {
                sesion.revocacion = Some(credencial.revocacion);
                sesion
            }
            Err(error) if matches!(error.estado, 401 | 403) => {
                perfil.olvidar()?;
                entrar(&contexto)?
            }
            Err(error) => return Err(io::Error::other(error)),
        },
        None => entrar(&contexto)?,
    };
    perfil.guardar(&sesion)?;
    let contexto = Arc::new(contexto);
    let resultado = tablero(&contexto, &mut perfil, sesion);
    if let Ok(Some(mensaje)) = &resultado {
        println!("{mensaje}");
    }
    resultado.map(|_| ())
}

fn entrar(contexto: &Contexto) -> io::Result<Sesion> {
    println!("TrazaLab Monitor");
    println!("Genera en Seguridad un codigo de consola, de un solo uso y vigente por 60 minutos.");
    println!("Este codigo inicia tu sesion tecnica; no sirve para dar de alta una PC.");
    let correo = pedir("Correo: ")?;
    let codigo = pedir_codigo("Codigo de consola (Ctrl+V para pegar, luego Enter): ")?;
    if correo.len() > 254 || codigo.len() > 128 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Correo o codigo demasiado largo.",
        ));
    }
    contexto
        .consultar(Solicitud::Entrar { correo, codigo })
        .map_err(io::Error::other)
}

fn pedir(mensaje: &str) -> io::Result<String> {
    print!("{mensaje}");
    io::stdout().flush()?;
    let mut linea = String::new();
    io::stdin().read_line(&mut linea)?;
    let valor = linea.trim();
    if valor.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "No se recibio un valor.",
        ));
    }
    Ok(valor.to_owned())
}

pub fn pedir_codigo(mensaje: &str) -> io::Result<String> {
    #[cfg(feature = "ensayo-local")]
    {
        use std::io::IsTerminal;
        if !io::stdin().is_terminal()
            && std::env::args().nth(1).is_some_and(|accion| {
                matches!(accion.as_str(), "--aprovisionar-ensayo" | "--probar-ensayo")
            })
        {
            return pedir(mensaje);
        }
    }
    print!("{mensaje}");
    io::stdout().flush()?;
    let resultado = pantalla::leer_oculto();
    println!();
    resultado
}

pub fn confirmar_dato_equipo(
    mensaje: &str,
    detectado: Option<String>,
    max_caracteres: usize,
) -> io::Result<String> {
    let valor = if let Some(detectado) = detectado {
        println!("{mensaje} detectado: {detectado}");
        print!("Presiona Enter para confirmarlo o escribe una correccion: ");
        io::stdout().flush()?;
        let mut linea = String::new();
        io::stdin().read_line(&mut linea)?;
        let correccion = linea.trim();
        if correccion.is_empty() {
            detectado
        } else {
            correccion.to_owned()
        }
    } else {
        println!("No se pudo detectar {mensaje}.");
        pedir(&format!("{mensaje}: "))?
    };

    let valor = valor.trim();
    if valor.is_empty() || valor.chars().count() > max_caracteres {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{mensaje} es obligatorio y admite hasta {max_caracteres} caracteres."),
        ));
    }
    Ok(valor.to_owned())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Vista {
    Inicio,
    Componentes,
    Eventos,
    Conexion,
    Mantenimiento,
}

const OPCIONES: [(Vista, &str); 4] = [
    (Vista::Componentes, "Componentes"),
    (Vista::Eventos, "Eventos recientes"),
    (Vista::Conexion, "Probar conexion"),
    (Vista::Mantenimiento, "Modo mantenimiento"),
];

struct Tablero {
    vista: Vista,
    seleccion: usize,
    desplazamiento: usize,
    resumen: Resumen,
    inventario: Inventario,
    eventos: Vec<Evento>,
    mensaje: String,
    comando: Option<String>,
    confirmar: bool,
}

impl Tablero {
    fn nuevo() -> Self {
        Self {
            vista: Vista::Inicio,
            seleccion: 0,
            desplazamiento: 0,
            resumen: Resumen::default(),
            inventario: Inventario::default(),
            eventos: Vec::new(),
            mensaje: String::new(),
            comando: None,
            confirmar: false,
        }
    }

    fn cambiar(&mut self, vista: Vista) -> SolicitudDatos {
        self.vista = vista;
        self.desplazamiento = 0;
        self.confirmar = false;
        self.mensaje.clear();
        match self.vista {
            Vista::Inicio | Vista::Mantenimiento => SolicitudDatos::Resumen,
            Vista::Componentes => SolicitudDatos::Componentes(true),
            Vista::Eventos => SolicitudDatos::Eventos,
            Vista::Conexion => SolicitudDatos::Conexion,
        }
    }

    fn mostrar(&self, sesion: &Sesion) -> Vec<String> {
        let equipo = &self.resumen.equipo;
        let mut filas = vec![
            "TrazaLab Monitor".to_owned(),
            format!("{} | {}", sesion.correo, sesion.rol),
            String::new(),
        ];
        match self.vista {
            Vista::Inicio => {
                let cpu = self
                    .resumen
                    .cpu_porcentaje
                    .map_or("...".to_owned(), |valor| format!("{valor:.3} %"));
                let ram = self.resumen.ram_bytes.map_or("...".to_owned(), |valor| {
                    format!("{:.2} MiB", valor as f64 / 1_048_576.0)
                });
                filas.extend([
                    format!("Proceso del monitor  CPU {cpu} | RAM {ram}"),
                    format!(
                        "Equipo: {}  Serie: {}",
                        equipo.codigo_qr,
                        mostrar(&equipo.serie)
                    ),
                    format!(
                        "Modelo: {} {}",
                        mostrar(&equipo.marca),
                        mostrar(&equipo.modelo)
                    ),
                    format!(
                        "Ubicacion: {} / {} / {} / {}",
                        mostrar(&equipo.sede),
                        mostrar(&equipo.edificio),
                        equipo.piso.as_ref().map_or_else(
                            || "-".to_owned(),
                            |piso| piso
                                .as_str()
                                .map_or_else(|| piso.to_string(), ToOwned::to_owned)
                        ),
                        mostrar(&equipo.aula)
                    ),
                    format!(
                        "Conexion: {} | Energia: {}",
                        etiqueta(&equipo.conectividad),
                        etiqueta(&equipo.energia)
                    ),
                    format!(
                        "Ultima comunicacion: {}",
                        mostrar(&equipo.ultima_comunicacion)
                    ),
                    format!(
                        "Modo mantenimiento: {}",
                        if equipo.mantenimiento_activo {
                            "activo"
                        } else {
                            "inactivo"
                        }
                    ),
                    format!(
                        "Envios pendientes: {} | Descartados: {}",
                        self.resumen.pendientes, self.resumen.descartados
                    ),
                ]);
                if let (Some(serie), Some(detectada)) =
                    (&equipo.serie, &self.resumen.serie_detectada)
                    && !serie.eq_ignore_ascii_case(detectada)
                {
                    filas.push(format!("Serie local distinta: {detectada}"));
                }
                if let Some(error) = &self.resumen.error_coleccion {
                    filas.push(error.clone());
                }
                filas.push(String::new());
                for (indice, (_, texto)) in OPCIONES.iter().enumerate() {
                    let cursor = if self.seleccion == indice { '>' } else { ' ' };
                    filas.push(format!("{cursor} {}. {texto}", indice + 1));
                }
            }
            Vista::Componentes => {
                filas.push("Componentes detectados | R para actualizar".to_owned());
                if self.inventario.componentes.is_empty() {
                    filas.push("Windows aun no entrego componentes de inventario.".to_owned());
                }
                for componente in self
                    .inventario
                    .componentes
                    .iter()
                    .skip(self.desplazamiento)
                    .take(12)
                {
                    let nombre = componente
                        .nombre
                        .as_deref()
                        .or(componente.modelo.as_deref())
                        .unwrap_or("-");
                    filas.push(format!(
                        "{} | {} | serie {}",
                        componente.tipo,
                        nombre,
                        mostrar(&componente.numero_serie)
                    ));
                }
            }
            Vista::Eventos => {
                filas.push("Eventos recientes de Windows".to_owned());
                if self.eventos.is_empty() {
                    filas.push("Sin eventos registrados en esta ejecucion.".to_owned());
                }
                for evento in self.eventos.iter().skip(self.desplazamiento).take(12) {
                    let descripcion = evento
                        .datos
                        .get("descripcion")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("-");
                    let detalle = evento
                        .datos
                        .get("tipoComponente")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    filas.push(format!(
                        "{} | {descripcion} {detalle}",
                        evento.observado_utc
                    ));
                }
            }
            Vista::Conexion => {
                filas.extend([
                    "Prueba de conexion a TrazaLab".to_owned(),
                    "Enter repite la solicitud HTTPS.".to_owned(),
                ]);
            }
            Vista::Mantenimiento => {
                filas.push(format!("Modo de mantenimiento de {}", equipo.codigo_qr));
                let (estado, accion) = if equipo.mantenimiento_activo {
                    ("Activo", "finalizar")
                } else {
                    ("Inactivo", "activar")
                };
                filas.push(format!("Estado: {estado}."));
                filas.push(if self.confirmar {
                    format!("Confirma con Enter que deseas {accion} el modo.")
                } else {
                    format!("Enter para {accion} el modo.")
                });
            }
        }
        if !self.mensaje.is_empty() {
            filas.push(self.mensaje.clone());
        }
        let ayuda = match self.vista {
            Vista::Inicio => "1-4 o flechas: elegir | Enter: abrir | Esc: salir",
            Vista::Componentes => "Flechas: recorrer | R: actualizar | Esc: volver",
            Vista::Eventos => "Flechas: recorrer | Esc: volver",
            Vista::Conexion => "Enter: repetir HTTPS | Esc: volver",
            Vista::Mantenimiento if self.confirmar => "Enter: confirmar | Esc: cancelar",
            Vista::Mantenimiento => "Enter: solicitar cambio | Esc: volver",
        };
        filas.push(self.comando.as_ref().map_or_else(
            || format!("{ayuda} | /logout: cerrar sesion"),
            |comando| format!("Comando: /{comando} | Esc: cancelar"),
        ));
        filas
    }

    fn tecla(&mut self, tecla: Tecla) -> Accion {
        if let Some(comando) = &mut self.comando {
            match tecla {
                Tecla::Esc => self.comando = None,
                Tecla::Enter if comando == "logout" => return Accion::Logout,
                Tecla::Enter => {
                    self.comando = None;
                    self.mensaje = "Comando desconocido.".to_owned();
                }
                Tecla::Borrar => {
                    comando.pop();
                }
                Tecla::Caracter(letra) if letra.is_ascii_alphabetic() && comando.len() < 16 => {
                    comando.push(letra)
                }
                _ => {}
            }
            return Accion::Ninguna;
        }
        let cantidad = match self.vista {
            Vista::Componentes => self.inventario.componentes.len(),
            Vista::Eventos => self.eventos.len(),
            _ => 0,
        };
        match tecla {
            Tecla::Interrumpir => Accion::Salir,
            Tecla::Caracter('/') => {
                self.comando = Some(String::new());
                Accion::Ninguna
            }
            Tecla::Esc if self.confirmar => {
                self.confirmar = false;
                Accion::Ninguna
            }
            Tecla::Esc if self.vista == Vista::Inicio => Accion::Salir,
            Tecla::Esc => Accion::Consultar(self.cambiar(Vista::Inicio)),
            Tecla::Arriba if self.vista == Vista::Inicio => {
                self.seleccion = (self.seleccion + OPCIONES.len() - 1) % OPCIONES.len();
                Accion::Ninguna
            }
            Tecla::Abajo if self.vista == Vista::Inicio => {
                self.seleccion = (self.seleccion + 1) % OPCIONES.len();
                Accion::Ninguna
            }
            Tecla::Arriba => {
                self.desplazamiento = self.desplazamiento.saturating_sub(1);
                Accion::Ninguna
            }
            Tecla::Abajo => {
                self.desplazamiento = (self.desplazamiento + 1).min(cantidad.saturating_sub(1));
                Accion::Ninguna
            }
            Tecla::Enter if self.vista == Vista::Inicio => {
                Accion::Consultar(self.cambiar(OPCIONES[self.seleccion].0))
            }
            Tecla::Caracter(numero @ '1'..='4') if self.vista == Vista::Inicio => {
                Accion::Consultar(self.cambiar(OPCIONES[(numero as u8 - b'1') as usize].0))
            }
            Tecla::Enter if self.vista == Vista::Conexion => {
                Accion::Consultar(SolicitudDatos::Conexion)
            }
            Tecla::Caracter('r' | 'R') if self.vista == Vista::Componentes => {
                Accion::Consultar(SolicitudDatos::Componentes(true))
            }
            Tecla::Enter
                if self.vista == Vista::Mantenimiento
                    && !self.resumen.equipo.codigo_qr.is_empty() =>
            {
                if self.confirmar {
                    self.confirmar = false;
                    Accion::Consultar(SolicitudDatos::Mantenimiento(
                        !self.resumen.equipo.mantenimiento_activo,
                    ))
                } else {
                    self.confirmar = true;
                    Accion::Ninguna
                }
            }
            _ => Accion::Ninguna,
        }
    }
}

fn mostrar(valor: &Option<String>) -> &str {
    valor.as_deref().unwrap_or("-")
}

fn etiqueta(valor: &Option<String>) -> String {
    mostrar(valor).replace('_', " ")
}

enum Accion {
    Ninguna,
    Consultar(SolicitudDatos),
    Salir,
    Logout,
}

#[derive(Clone, Copy)]
enum SolicitudDatos {
    Resumen,
    Componentes(bool),
    Eventos,
    Conexion,
    Mantenimiento(bool),
    Renovar,
}

enum Datos {
    Resumen(Resumen),
    Componentes(Inventario),
    Eventos(Vec<Evento>),
    Conexion(Conexion),
    Mantenimiento(Equipo),
    Renovada(Sesion),
}

fn consultar(
    contexto: &Contexto,
    accion: SolicitudDatos,
    token: String,
) -> Result<Datos, ErrorApi> {
    match accion {
        SolicitudDatos::Resumen => contexto
            .consultar(Solicitud::Resumen { token })
            .map(Datos::Resumen),
        SolicitudDatos::Componentes(actualizar) => contexto
            .consultar(Solicitud::Componentes { token, actualizar })
            .map(Datos::Componentes),
        SolicitudDatos::Eventos => contexto
            .consultar(Solicitud::Eventos { token })
            .map(Datos::Eventos),
        SolicitudDatos::Conexion => contexto
            .consultar(Solicitud::Conexion { token })
            .map(Datos::Conexion),
        SolicitudDatos::Mantenimiento(activo) => contexto
            .consultar(Solicitud::Mantenimiento { token, activo })
            .map(Datos::Mantenimiento),
        SolicitudDatos::Renovar => contexto
            .consultar(Solicitud::Renovar { renovacion: token })
            .map(Datos::Renovada),
    }
}

fn tablero(
    contexto: &Arc<Contexto>,
    perfil: &mut Perfil,
    mut sesion: Sesion,
) -> io::Result<Option<String>> {
    let mut pantalla = Pantalla::abrir()?;
    let mut tablero = Tablero::nuevo();
    let listo = Arc::new(Handle::evento()?);
    let aviso = listo.clone();
    let (ordenes, trabajo) = mpsc::channel::<(SolicitudDatos, String)>();
    let (resultados, datos) = mpsc::channel();
    let cliente = contexto.clone();
    std::thread::spawn(move || {
        while let Ok((accion, token)) = trabajo.recv() {
            if resultados.send(consultar(&cliente, accion, token)).is_err() {
                break;
            }
            aviso.activar();
        }
    });
    let mut renovar = proxima_renovacion(&sesion);
    let mut proxima_lectura = Instant::now();
    let mut forzada = None;
    let mut en_curso = false;
    let logout = loop {
        if let Ok(resultado) = datos.try_recv() {
            en_curso = false;
            match resultado {
                Ok(Datos::Resumen(resumen)) => tablero.resumen = resumen,
                Ok(Datos::Componentes(inventario)) => tablero.inventario = inventario,
                Ok(Datos::Eventos(eventos)) => tablero.eventos = eventos,
                Ok(Datos::Conexion(conexion)) => {
                    tablero.resumen.equipo = conexion.equipo;
                    tablero.mensaje = format!(
                        "TrazaLab respondio en {} ms (HTTPS).",
                        conexion.milisegundos
                    );
                }
                Ok(Datos::Mantenimiento(equipo)) => {
                    tablero.resumen.equipo = equipo;
                    tablero.mensaje = "TrazaLab confirmo el estado.".to_owned();
                }
                Ok(Datos::Renovada(mut nueva)) => {
                    nueva.revocacion = sesion.revocacion.take();
                    sesion = nueva;
                    perfil.guardar(&sesion)?;
                    renovar = proxima_renovacion(&sesion);
                    tablero.mensaje.clear();
                }
                Err(error) if matches!(error.estado, 401 | 403) => {
                    perfil.olvidar()?;
                    return Ok(Some(
                        "La sesion ya no esta autorizada. Abre trazalab con un nuevo codigo."
                            .to_owned(),
                    ));
                }
                Err(error) => {
                    tablero.mensaje = error.to_string();
                    if Instant::now() >= renovar {
                        renovar = Instant::now() + Duration::from_secs(5);
                    }
                }
            }
        }
        let ahora = Instant::now();
        if !en_curso {
            let accion = if ahora >= renovar {
                Some(SolicitudDatos::Renovar)
            } else if forzada.is_some() {
                forzada.take()
            } else if ahora >= proxima_lectura {
                match tablero.vista {
                    Vista::Inicio => Some(SolicitudDatos::Resumen),
                    Vista::Componentes => Some(SolicitudDatos::Componentes(false)),
                    Vista::Eventos => Some(SolicitudDatos::Eventos),
                    Vista::Conexion | Vista::Mantenimiento => None,
                }
            } else {
                None
            };
            if let Some(accion) = accion {
                let token = if matches!(accion, SolicitudDatos::Renovar) {
                    sesion.renovacion.clone()
                } else {
                    sesion.token.clone()
                };
                ordenes.send((accion, token)).map_err(io::Error::other)?;
                en_curso = true;
                proxima_lectura = ahora
                    + if tablero.vista == Vista::Eventos {
                        Duration::from_millis(250)
                    } else {
                        Duration::from_secs(1)
                    };
            }
        }
        pantalla.dibujar(&tablero.mostrar(&sesion))?;
        let espera = if en_curso {
            1_000
        } else {
            let proxima = if matches!(tablero.vista, Vista::Conexion | Vista::Mantenimiento) {
                renovar
            } else {
                proxima_lectura.min(renovar)
            };
            proxima
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, 1_000) as u32
        };
        if let Some(tecla) = pantalla.esperar(&listo, espera)? {
            match tablero.tecla(tecla) {
                Accion::Ninguna => {}
                Accion::Consultar(accion) => forzada = Some(accion),
                Accion::Salir => break false,
                Accion::Logout => break true,
            }
        }
    };
    drop(pantalla);
    if logout || perfil.compartido() {
        perfil.olvidar()?;
        let revocacion = sesion.revocacion.ok_or_else(sesion_incompleta)?;
        perfil.revocar(contexto, revocacion)?;
        return Ok(Some("Sesion local cerrada.".to_owned()));
    }
    Ok(None)
}

fn proxima_renovacion(sesion: &Sesion) -> Instant {
    Instant::now() + Duration::from_secs(sesion.expira_en.saturating_sub(20).max(1))
}

fn sesion_incompleta() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "TrazaLab no devolvio una credencial de cierre.",
    )
}
