use std::net::SocketAddr;

use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::aplicacion::estado::EstadoMuestras;
use crate::configuracion::RUTA_MUESTRA;

pub fn escuchar(direccion: SocketAddr) -> Result<Server, String> {
    Server::http(direccion).map_err(|error| error.to_string())
}

pub fn atender(servidor: Server, estado: EstadoMuestras) {
    for solicitud in servidor.incoming_requests() {
        atender_solicitud(solicitud, &estado);
    }
}

fn atender_solicitud(solicitud: Request, estado: &EstadoMuestras) {
    let metodo = solicitud.method().clone();
    let ruta = solicitud.url().to_owned();

    if metodo != Method::Get {
        responder_texto(solicitud, "Método no permitido", StatusCode(405));
        return;
    }

    match ruta.as_str() {
        "/" => responder_estatico(
            solicitud,
            include_bytes!("../../web/index.html"),
            "text/html; charset=utf-8",
        ),
        "/monitor.css" => responder_estatico(
            solicitud,
            include_bytes!("../../web/monitor.css"),
            "text/css; charset=utf-8",
        ),
        "/monitor.js" => responder_estatico(
            solicitud,
            include_bytes!("../../web/monitor.js"),
            "text/javascript; charset=utf-8",
        ),
        "/favicon.svg" => responder_estatico(
            solicitud,
            include_bytes!("../../web/favicon.svg"),
            "image/svg+xml",
        ),
        RUTA_MUESTRA => responder_muestra(solicitud, estado),
        _ => responder_texto(solicitud, "No encontrado", StatusCode(404)),
    }
}

fn responder_estatico(solicitud: Request, contenido: &'static [u8], tipo: &str) {
    let Ok(encabezado_tipo) = Header::from_bytes("Content-Type", tipo) else {
        return;
    };
    let respuesta = Response::from_data(contenido)
        .with_status_code(StatusCode(200))
        .with_header(encabezado_tipo);
    let _ = solicitud.respond(respuesta);
}

fn responder_muestra(solicitud: Request, estado: &EstadoMuestras) {
    let muestra = estado
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(contenido) = serde_json::to_vec(&*muestra) else {
        responder_texto(
            solicitud,
            "No fue posible construir la muestra",
            StatusCode(500),
        );
        return;
    };
    let Ok(encabezado_tipo) = Header::from_bytes("Content-Type", "application/json; charset=utf-8")
    else {
        return;
    };
    let Ok(encabezado_cache) = Header::from_bytes("Cache-Control", "no-store") else {
        return;
    };
    let respuesta = Response::from_data(contenido)
        .with_status_code(StatusCode(200))
        .with_header(encabezado_tipo)
        .with_header(encabezado_cache);
    let _ = solicitud.respond(respuesta);
}

fn responder_texto(solicitud: Request, contenido: &str, estado: StatusCode) {
    let Ok(encabezado_tipo) = Header::from_bytes("Content-Type", "text/plain; charset=utf-8")
    else {
        return;
    };
    let respuesta = Response::from_string(contenido)
        .with_status_code(estado)
        .with_header(encabezado_tipo);
    let _ = solicitud.respond(respuesta);
}
