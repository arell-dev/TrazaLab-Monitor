mod consola;
mod infraestructura;
mod protocolo;
mod servicio;

use std::io;

pub fn iniciar() -> io::Result<()> {
    let argumentos: Vec<String> = std::env::args().skip(1).collect();
    match argumentos.as_slice() {
        [] => consola::ejecutar(),
        [opcion] if opcion == "--servicio" => servicio::despachar(),
        [opcion] if opcion == "--inventario-interno" => servicio::exportar_lectura(),
        [opcion, url] if opcion == "--aprovisionar" => servicio::aprovisionar(url, false),
        [opcion, url, perfil] if opcion == "--aprovisionar" && perfil == "--perfil-compartido" => {
            servicio::aprovisionar(url, true)
        }
        #[cfg(feature = "ensayo-local")]
        [opcion, url, ruta] if opcion == "--aprovisionar-ensayo" => {
            servicio::aprovisionar_en(url, false, std::path::Path::new(ruta))
        }
        #[cfg(feature = "ensayo-local")]
        [opcion, ruta] if opcion == "--ensayo" => servicio::ensayo(std::path::Path::new(ruta)),
        #[cfg(feature = "ensayo-local")]
        [opcion, ruta] if opcion == "--consola-ensayo" => {
            consola::ensayo(std::path::Path::new(ruta))
        }
        #[cfg(feature = "ensayo-local")]
        [opcion, ruta] if opcion == "--probar-ensayo" => {
            consola::probar_ensayo(std::path::Path::new(ruta))
        }
        [opcion] if opcion == "--help" || opcion == "-h" => {
            println!("trazalab                              Abrir consola de TrazaLab");
            println!("trazalab --aprovisionar <url-https>    Vincular esta instalacion");
            println!("         [--perfil-compartido]         Pedir un codigo en cada apertura");
            Ok(())
        }
        [opcion] if opcion == "--version" || opcion == "-V" => {
            println!("trazalab {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Ejecuta trazalab --help.",
        )),
    }
}
