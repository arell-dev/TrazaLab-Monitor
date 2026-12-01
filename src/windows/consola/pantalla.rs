use std::io::{self, Write};

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Console::{
    CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, ENABLE_WINDOW_INPUT,
    GetConsoleMode, GetConsoleScreenBufferInfo, GetStdHandle, INPUT_RECORD, KEY_EVENT,
    LEFT_CTRL_PRESSED, RIGHT_CTRL_PRESSED, ReadConsoleInputW, SHIFT_PRESSED, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleMode,
};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Threading::{ResetEvent, WaitForMultipleObjects};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DOWN, VK_ESCAPE, VK_INSERT, VK_RETURN, VK_UP, VK_V,
};

use crate::windows::infraestructura::api::revisar;
use crate::windows::infraestructura::recursos::Handle;

const ENTRADA_CRUDA: u32 = ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT;

#[derive(Clone, Copy)]
pub enum Tecla {
    Arriba,
    Abajo,
    Enter,
    Esc,
    Borrar,
    Interrumpir,
    Pegar,
    Caracter(char),
}

pub fn leer_oculto() -> io::Result<String> {
    let entrada = Modo::cambiar(STD_INPUT_HANDLE, 0, ENTRADA_CRUDA)?;
    let mut codigo = String::new();
    loop {
        match leer_tecla(entrada.handle)? {
            Some(Tecla::Enter) if !codigo.trim().is_empty() => return Ok(codigo.trim().to_owned()),
            Some(Tecla::Enter) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Ingresa un codigo antes de presionar Enter.",
                ));
            }
            Some(Tecla::Esc | Tecla::Interrumpir) => {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Entrada cancelada.",
                ));
            }
            Some(Tecla::Borrar) => {
                codigo.pop();
            }
            Some(Tecla::Pegar) => {
                codigo.clear();
                if pegar_portapapeles(&mut codigo) > 0 {
                    print!(" [pegado y oculto]");
                } else {
                    print!(" [portapapeles vacio o no disponible]");
                }
                io::stdout().flush()?;
            }
            Some(Tecla::Caracter(letra))
                if letra.is_ascii() && !letra.is_control() && codigo.len() < 128 =>
            {
                codigo.push(letra);
            }
            _ => {}
        }
    }
}

fn pegar_portapapeles(codigo: &mut String) -> usize {
    if codigo.len() >= 128 || unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
        return 0;
    }
    let portapapeles = Portapapeles;
    let memoria = unsafe { GetClipboardData(13) };
    if memoria.is_null() {
        return 0;
    }
    let longitud = unsafe { GlobalSize(memoria) } / std::mem::size_of::<u16>();
    if longitud == 0 {
        return 0;
    }
    let texto = unsafe { GlobalLock(memoria) }.cast::<u16>();
    if texto.is_null() {
        return 0;
    }
    let memoria_bloqueada = MemoriaPortapapeles(memoria);
    let disponible = 128usize.saturating_sub(codigo.len());
    let unidades = unsafe { std::slice::from_raw_parts(texto, longitud.min(4096)) };
    let pegado = codigo_desde_portapapeles(unidades, disponible);
    let longitud_pegada = pegado.len();
    codigo.push_str(&pegado);
    drop(memoria_bloqueada);
    drop(portapapeles);
    longitud_pegada
}

fn codigo_desde_portapapeles(unidades: &[u16], limite: usize) -> String {
    let fin = unidades
        .iter()
        .position(|unidad| *unidad == 0)
        .unwrap_or(unidades.len());
    let texto = String::from_utf16_lossy(&unidades[..fin]);
    texto
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|caracter| caracter.is_ascii_graphic())
        .take(limite)
        .collect()
}

struct Portapapeles;

impl Drop for Portapapeles {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

struct MemoriaPortapapeles(windows_sys::Win32::Foundation::HGLOBAL);

impl Drop for MemoriaPortapapeles {
    fn drop(&mut self) {
        unsafe { GlobalUnlock(self.0) };
    }
}

struct Modo {
    handle: HANDLE,
    original: u32,
}

impl Modo {
    fn cambiar(objetivo: u32, activar: u32, desactivar: u32) -> io::Result<Self> {
        let handle = unsafe { GetStdHandle(objetivo) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Abre trazalab en una terminal Windows.",
            ));
        }
        let mut original = 0;
        if unsafe { GetConsoleMode(handle, &mut original) } == 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Abre trazalab en una terminal Windows.",
            ));
        }
        revisar(unsafe { SetConsoleMode(handle, (original | activar) & !desactivar) })?;
        Ok(Self { handle, original })
    }
}

impl Drop for Modo {
    fn drop(&mut self) {
        unsafe { SetConsoleMode(self.handle, self.original) };
    }
}

pub struct Pantalla {
    entrada: Modo,
    salida: Modo,
    anterior: Vec<String>,
    tamano: (usize, usize),
}

impl Pantalla {
    pub fn abrir() -> io::Result<Self> {
        let entrada = Modo::cambiar(STD_INPUT_HANDLE, ENABLE_WINDOW_INPUT, ENTRADA_CRUDA)?;
        let salida = Modo::cambiar(
            STD_OUTPUT_HANDLE,
            ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            0,
        )?;
        let pantalla = Self {
            entrada,
            salida,
            anterior: Vec::new(),
            tamano: (0, 0),
        };
        let mut stdout = io::stdout().lock();
        stdout.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J")?;
        stdout.flush()?;
        Ok(pantalla)
    }

    pub fn dibujar(&mut self, contenido: &[String]) -> io::Result<()> {
        let mut area = CONSOLE_SCREEN_BUFFER_INFO::default();
        revisar(unsafe { GetConsoleScreenBufferInfo(self.salida.handle, &mut area) })?;
        let columnas = usize::try_from(area.srWindow.Right - area.srWindow.Left + 1).unwrap_or(1);
        let filas = usize::try_from(area.srWindow.Bottom - area.srWindow.Top + 1).unwrap_or(1);
        let tamano = (columnas, filas);
        let actual = encuadrar(contenido, columnas, filas);
        let mut stdout = io::stdout().lock();
        if tamano != self.tamano {
            stdout.write_all(b"\x1b[2J")?;
            self.anterior.clear();
            self.tamano = tamano;
        }
        for indice in 0..actual.len().max(self.anterior.len()) {
            if actual.get(indice) != self.anterior.get(indice) {
                write!(
                    stdout,
                    "\x1b[{};1H\x1b[2K{}",
                    indice + 1,
                    actual.get(indice).map_or("", String::as_str)
                )?;
            }
        }
        self.anterior = actual;
        stdout.flush()
    }

    pub fn esperar(&self, actualizacion: &Handle, espera: u32) -> io::Result<Option<Tecla>> {
        let eventos = [self.entrada.handle, actualizacion.raw()];
        let listo =
            unsafe { WaitForMultipleObjects(eventos.len() as u32, eventos.as_ptr(), 0, espera) };
        match listo {
            WAIT_OBJECT_0 => leer_tecla(self.entrada.handle),
            WAIT_TIMEOUT => Ok(None),
            codigo if codigo == WAIT_OBJECT_0 + 1 => {
                revisar(unsafe { ResetEvent(actualizacion.raw()) })?;
                Ok(None)
            }
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl Drop for Pantalla {
    fn drop(&mut self) {
        let mut stdout = io::stdout().lock();
        let _ = stdout.write_all(b"\x1b[?25h\x1b[?1049l");
        let _ = stdout.flush();
    }
}

fn leer_tecla(entrada: HANDLE) -> io::Result<Option<Tecla>> {
    let mut evento = INPUT_RECORD::default();
    let mut leidos = 0;
    revisar(unsafe { ReadConsoleInputW(entrada, &mut evento, 1, &mut leidos) })?;
    if leidos == 0 || u32::from(evento.EventType) != KEY_EVENT {
        return Ok(None);
    }
    // EventType identifica el miembro Byte de la union de entrada.
    let tecla = unsafe { evento.Event.KeyEvent };
    if tecla.bKeyDown == 0 {
        return Ok(None);
    }
    let control = tecla.dwControlKeyState & (LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED) != 0;
    let pegar = (control && tecla.wVirtualKeyCode == VK_V)
        || (tecla.wVirtualKeyCode == VK_INSERT && tecla.dwControlKeyState & SHIFT_PRESSED != 0);
    let tecla = if pegar {
        Some(Tecla::Pegar)
    } else {
        match tecla.wVirtualKeyCode {
            VK_UP => Some(Tecla::Arriba),
            VK_DOWN => Some(Tecla::Abajo),
            VK_RETURN => Some(Tecla::Enter),
            VK_ESCAPE => Some(Tecla::Esc),
            VK_BACK => Some(Tecla::Borrar),
            _ => match unsafe { tecla.uChar.UnicodeChar } {
                22 if control => Some(Tecla::Pegar),
                3 => Some(Tecla::Interrumpir),
                0 => None,
                codigo => char::from_u32(u32::from(codigo)).map(Tecla::Caracter),
            },
        }
    };
    Ok(tecla)
}

fn encuadrar(contenido: &[String], columnas: usize, filas: usize) -> Vec<String> {
    // Dejar la ultima columna vacia evita el ajuste automatico de Windows Terminal.
    let ancho = columnas.saturating_sub(1).min(110);
    if ancho < 12 || filas < 4 {
        return vec!["Amplia la terminal".chars().take(ancho).collect()];
    }
    let borde = format!("+{}+", "-".repeat(ancho - 2));
    let interior = ancho - 4;
    let disponibles = filas - 2;
    let mut cuadro = vec![borde.clone()];
    let formatear = |texto: &str| {
        format!(
            "| {:<interior$} |",
            ascii_seguro(texto).take(interior).collect::<String>()
        )
    };
    if contenido.len() > disponibles {
        cuadro.extend(
            contenido
                .iter()
                .take(disponibles - 1)
                .map(|fila| formatear(fila)),
        );
        cuadro.push(formatear(contenido.last().map_or("", String::as_str)));
    } else {
        cuadro.extend(contenido.iter().map(|fila| formatear(fila)));
    }
    cuadro.push(borde);
    cuadro
}

fn ascii_seguro(texto: &str) -> impl Iterator<Item = char> + '_ {
    texto.chars().map(|letra| match letra {
        'á' => 'a',
        'Á' => 'A',
        'é' => 'e',
        'É' => 'E',
        'í' => 'i',
        'Í' => 'I',
        'ó' => 'o',
        'Ó' => 'O',
        'ú' | 'ü' => 'u',
        'Ú' | 'Ü' => 'U',
        'ñ' => 'n',
        'Ñ' => 'N',
        ' '..='~' => letra,
        _ => '?',
    })
}

#[cfg(test)]
mod tests {
    use super::{codigo_desde_portapapeles, encuadrar};

    #[test]
    fn limpia_espacios_y_toma_una_sola_linea_del_portapapeles() {
        let texto = "  PC-002\r\nOTRO-CODIGO  "
            .encode_utf16()
            .collect::<Vec<_>>();
        assert_eq!(codigo_desde_portapapeles(&texto, 128), "PC-002");
    }

    #[test]
    fn limita_el_codigo_pegado_a_128_caracteres() {
        let texto = "X".repeat(160).encode_utf16().collect::<Vec<_>>();
        assert_eq!(codigo_desde_portapapeles(&texto, 128).len(), 128);
    }

    #[test]
    fn conserva_el_rectangulo_ascii_y_neutraliza_texto_de_control() {
        let cuadro = encuadrar(
            &["Sede Piúra\x1b[2J".to_owned(), "Opciones".to_owned()],
            21,
            8,
        );
        assert!(
            cuadro
                .iter()
                .all(|fila| fila.len() == 20 && fila.is_ascii())
        );
        assert_eq!(cuadro[0], "+------------------+");
        assert!(cuadro[1].contains("Sede Piura?[2J"));
        assert_eq!(cuadro.first(), cuadro.last());
    }
}
