fn main() {
    if let Err(error) = trazalab_monitor::iniciar() {
        eprintln!("No fue posible iniciar TrazaLab Monitor: {error}");
        std::process::exit(1);
    }
}
