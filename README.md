# TrazaLab Monitor

`TrazaLab Monitor` es una demo local del agente Windows complementario de TrazaLab. Está escrita en Rust y vive en un repositorio Git independiente en `Proyecto/trazalab-monitor`. Su repositorio no tiene remoto.

La demo lee métricas del equipo y de su propio proceso, conserva la muestra más reciente en memoria y la presenta en una página local. No envía datos a TrazaLab ni a otro servidor, no accede a PostgreSQL y no implementa instalación como servicio de Windows. La integración con la API de TrazaLab requiere contrato, autenticación y autorización acordados.

## Requisitos

- Windows 10/11 x64.
- Rust 1.100.1 para el target MSVC, fijado en `rust-toolchain.toml`.
- Enlace nativo MSVC disponible en el equipo de desarrollo.

Rust se puede instalar mediante WinGet:

```powershell
winget install --id Rustlang.Rustup --exact --source winget --architecture x64
```

Abre una nueva terminal después de instalar Rust. Comprueba las herramientas con:

```powershell
rustup show active-toolchain
rustc --version
cargo --version
```

## Ejecutar la demo

Desde esta carpeta:

```powershell
cargo run --locked
```

Deja la terminal abierta y visita <http://127.0.0.1:8765>. Para producir un ejecutable optimizado:

```powershell
cargo build --release --locked
```

El binario queda en `target\release\trazalab-monitor.exe`. Al ejecutarlo se inicia el recolector y el servidor de la página. La dirección está fijada a loopback; el puerto 8765 debe estar libre. Cierra la terminal o el proceso para detener la demo.

## Métricas y límites

| Métrica | Fuente | Alcance y límite |
|---|---|---|
| CPU del equipo | Contadores Windows PDH | Uso total del procesador. |
| CPU del proceso | `GetProcessTimes` | Se normaliza por el número de procesadores lógicos. |
| GPU del equipo | PDH `GPU Engine` | Mayor utilización de motor observada; no es una suma de motores. Requiere contadores disponibles del controlador WDDM. |
| GPU del proceso | Instancias PDH que incluyen su PID | Mayor utilización de motor atribuible al PID; puede no estar disponible según el controlador. |
| RAM del equipo | `GlobalMemoryStatusEx` | Memoria física usada y total. |
| RAM del proceso | `GetProcessMemoryInfo` | Working set residente del agente. |
| Disco del equipo | PDH `PhysicalDisk(_Total)` | Bytes leídos y escritos por segundo, agregados para discos físicos. |
| E/S del proceso | `GetProcessIoCounters` | Bytes de transferencia atribuidos por Windows; no equivale a una medición exacta de actividad física de disco ni separa por dispositivo. |
| Red del equipo | `GetIfTable2` | Tráfico de interfaces físicas activas. Incluye tráfico local y de Internet; no mide solo Internet. |

El muestreo ocurre cada 5 segundos. La página solicita la muestra al mismo intervalo y pausa las consultas mientras la pestaña está oculta. Las métricas tienen estado `disponible`, `calculando` o `no_disponible`; la demo no inventa un cero cuando Windows no entrega una lectura válida.

## Arquitectura

```text
src/
├── aplicacion.rs                 Arranque y coordinación de hilos
├── aplicacion/
│   ├── estado.rs                 Última muestra compartida en memoria
│   └── muestreador.rs            Ciclo de recolección
├── configuracion.rs              Dirección local e intervalo
├── datos.rs                       Tipos públicos del modelo
├── datos/
│   ├── metrica.rs                 Valor y estado de disponibilidad
│   └── muestra.rs                 Datos del equipo y del agente
├── recoleccion.rs                 Contrato del recolector
├── recoleccion/
│   └── windows.rs                 Composición de sensores de Windows
│       ├── contadores_pdh.rs      CPU, GPU y disco mediante PDH
│       ├── proceso.rs             CPU, RAM y E/S del propio proceso
│       ├── red.rs                 Tráfico de interfaces activas
│       └── sistema.rs             Memoria y procesadores lógicos
└── transporte/
    └── http_local.rs              Página estática y API de muestra
web/
├── index.html                     Estructura semántica de la página
├── monitor.css                    Presentación adaptable
└── monitor.js                     Formato y actualización de métricas
postman/
└── trazalab-monitor-demo.postman_collection.json
```

Los recursos web se incluyen en el binario. El servidor HTTP solo escucha en `127.0.0.1`; la API de demo no tiene autenticación porque no sale de este equipo. No reutilices este transporte para recibir datos de otros equipos.

## API local de prueba

`GET http://127.0.0.1:8765/api/v1/muestra` devuelve la última muestra JSON con marca temporal, datos del equipo y consumo del proceso. Importa `postman/trazalab-monitor-demo.postman_collection.json` en Postman y ejecuta la solicitud con la demo activa. El script de la colección verifica estado HTTP, estructura básica y estados de las métricas.

## Comprobaciones del proyecto

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

La compilación y las pruebas unitarias comprueban el código, pero no prueban compatibilidad con otros modelos de GPU, instalación como servicio, retransmisión sin conexión, autenticación del backend ni consumo representativo en laboratorios. Registra mediciones de CPU, RAM, disco y red antes de proponer despliegue o integración.

Para comparar el equipo sin la demo, con el agente y con la página abierta, usa `scripts/medir-recursos.ps1`. Cada ejecución dura dos minutos y resume lecturas del sistema y, si se proporciona un PID, del proceso. Ejecuta cada escenario por separado y registra si la página está abierta. Las cifras dependen de las aplicaciones activas y del tráfico de fondo del equipo.

### Medición local de referencia

El 29/11/2026 se tomaron 24 muestras cada 5 segundos por escenario en un equipo Windows x64 con 12 procesadores lógicos. Las aplicaciones de escritorio siguieron abiertas, por lo que el escenario sin la demo no representa un sistema inactivo.

| Escenario | CPU equipo | GPU equipo | RAM equipo | Disco lectura / escritura | Red recibida / enviada | CPU agente | RAM residente agente |
|---|---:|---:|---:|---:|---:|---:|---:|
| Sin agente ni página | 22,12 % | 18,17 % | 86,51 % | 3,47 / 20,87 MB/s | 0,01 / 0,01 MB/s | — | — |
| Solo agente | 11,54 % | 15,58 % | 86,17 % | 0,10 / 0,32 MB/s | 0,16 / 0,00 MB/s | 0,00 % | 14,39 MiB |
| Agente y página | 18,12 % | 16,79 % | 87,64 % | 0,49 / 1,28 MB/s | 0,43 / 0,01 MB/s | 0,01 % | 14,41 MiB |

La carga global cambia entre los intervalos y no permite atribuir sus diferencias al agente: el escenario sin la demo tuvo más CPU y escritura en disco que los dos escenarios con ella. La cifra de CPU por proceso se redondea a dos decimales. La GPU del proceso se mostró disponible en la API local, pero el contador WMI usado por el script no expuso una serie por PID; el motor GPU atribuible puede depender del controlador.
