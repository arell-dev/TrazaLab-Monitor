use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

pub const INTERVALO_MUESTREO: Duration = Duration::from_secs(5);
pub const RUTA_MUESTRA: &str = "/api/v1/muestra";

pub fn direccion_servidor() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8765)
}
