# TrazaLab Monitor

Agente de TrazaLab para Windows 10/11 x64. El servicio Windows registra observaciones del equipo y las envía a TrazaLab por HTTPS. El comando `trazalab` abre la consola del técnico. La aplicación se distribuye desde este proyecto Rust independiente.

La versión del proyecto es `0.0.10`, una beta inicial. La instalación como servicio en un equipo de laboratorio y la validación piloto permanecen pendientes. La compilación y las pruebas automatizadas no acreditan esas comprobaciones. La guía completa de operación, instalación, pruebas y distribución está en [`docs/operacion-windows.md`](docs/operacion-windows.md).

## Compilar el MSI local

En Windows con Rust MSVC y .NET SDK, ejecuta:

```powershell
.\scripts\crear-msi.ps1
```

El script compila el binario y el MSI x64 y copia `TrazaLabMonitor-v0.0.10-x64.msi` y su hash SHA-256 a `./instalador/`. Esa carpeta está excluida de Git. El MSI local no tiene firma Authenticode y es solo para pruebas en la PC de desarrollo.

## Instalar y vincular una PC

1. En **Seguridad**, un **Administrador** puede seleccionar una PC existente o autorizar el alta de una PC nueva en un aula de la sede activa. La autorización es de un solo uso y vence en 15 minutos.
2. Ejecuta el MSI de `./instalador/`. El asistente muestra la carpeta de binarios y la ruta fija `%ProgramData%\TrazaLabMonitor` para la configuración y la cola. La casilla **Agregar trazalab al PATH del sistema** aparece marcada; desmárcala si no quieres el comando en terminales nuevas. La instalación incluye el servicio y la CLI.
3. Abre **Vincular TrazaLab Monitor** desde Inicio. La ventana de PowerShell es parte del instalador y no descarga otro programa. Windows solicitará UAC para configurar el servicio y las carpetas protegidas. Ingresa el origen HTTPS del portal. Para un alta nueva, el agente lee serie, fabricante y modelo con WMI y permite confirmar o corregirlos antes de enviarlos.
4. Cuando el agente solicite el **código de alta de PC**, pega el código de un solo uso emitido en Seguridad (`Ctrl+V`) y presiona Enter. La entrada permanece oculta. Este código registra la PC y vence en 15 minutos; es distinto del código de consola.

El MSI instala el servicio como `LocalService` detenido hasta completar la vinculación. La configuración se protege con DPAPI y ACL; `%ProgramData%\TrazaLabMonitor` y su cola quedan fuera de la carpeta administrada por MSI. La desinstalación conserva los datos que no estén vacíos. `scripts/instalar.ps1` queda como procedimiento manual de desarrollo.

Consulta la versión instalada con `trazalab --version`. El MSI local se genera sin firma Authenticode y no debe distribuirse como paquete confiable. La firma, la comprobación automática de actualizaciones, la prueba de actualización mayor y la instalación como servicio en una PC de laboratorio siguen pendientes.

## Usar la consola

1. En **Seguridad** del portal oficial, como Administrador, Técnico de Soporte o Técnico de Laboratorio, verifica tu cuenta y genera un **código de consola**. Es de un uso y vence en una hora. Este código inicia tu sesión técnica; no registra una PC.
2. Abre una terminal nueva y ejecuta `trazalab`. Ingresa tu correo y pega el código de consola con `Ctrl+V`; el valor permanece oculto. La consola presenta el equipo, su ubicación, conectividad, energía y estado de mantenimiento.
3. Usa `1`–`4` o las flechas para elegir componentes, eventos, conexión HTTPS o modo mantenimiento. `Enter` abre la opción; `Esc` vuelve o sale. En componentes, `R` actualiza. Usa `/logout` para cerrar la sesión recordada de ese perfil Windows.

El monitor no aloja páginas ni abre puertos HTTP. El portal oficial se usa para emitir y revocar credenciales. La contraseña de la cuenta y PostgreSQL se gestionan en TrazaLab.

## Organización del código

| Módulo | Responsabilidad |
|---|---|
| `src/windows/consola` | Menús, dibujo ASCII, entrada de teclado y sesión del perfil de Windows. |
| `src/windows/servicio` | Ciclo de vida del servicio, observaciones nativas, inventario y operaciones de la consola. El inventario WMI se obtiene en un proceso breve y acotado, separado del servicio residente. |
| `src/windows/infraestructura` | HTTPS saliente, tubería local, cola persistente, DPAPI y manejo de recursos de Windows. |
| `src/windows/protocolo.rs` | Tipos y mensajes compartidos por el servicio, la consola y la API. |

## Interpretar las observaciones

| Dato | Fuente |
|---|---|
| Código QR, serie, marca, modelo y ubicación | Catálogo de TrazaLab. En el alta nueva, serie, marca y modelo se obtienen de WMI y se confirman antes del envío; ubicación y QR los asigna el backend. |
| Inventario detectado | Windows y hardware que expone sus datos. Los campos no disponibles quedan sin confirmar. |
| Componentes conectados o retirados | Notificaciones Plug and Play. Una detección no altera las asignaciones técnicas. |
| Eventos de Windows | Canales y proveedores previstos por el monitor, con fecha y fuente. |
| En línea y sin comunicación | Señal autenticada cada 5 s. TrazaLab marca sin comunicación a partir de 15 s de silencio. |
| Energía | Inicio observado y cierre notificado por Windows. Un corte de comunicación por sí solo deja la energía sin confirmar. |
| Modo mantenimiento | Acción confirmada y auditada de un técnico. El registro de una intervención usa el flujo ordinario de TrazaLab. |

Los eventos pendientes quedan en una cola local acotada. La conexión restablecida permite retransmitirlos. TrazaLab deduplica por UUID y conserva la fecha de observación junto a la de recepción. Desde Seguridad se puede revocar una instalación o una sesión propia. La instalación del reemplazo requiere un nuevo código de aprovisionamiento.

## Comprobar compilación y consumo

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

Ejecuta el medidor con el PID del servicio. Para sumar el proceso de consola, pasa ambos PID. Usa las mismas condiciones y duración para cada escenario.

```powershell
$servicio = Get-CimInstance Win32_Service -Filter "Name='TrazaLabMonitor'"
.\scripts\medir-recursos.ps1 -IdProceso $servicio.ProcessId -Escenario 'Servicio solo' -DuracionSegundos 120
```

El script registra CPU acumulada, RAM residente y privada y E/S del proceso. `-RutaJson` guarda el resultado. `-InterfazRed` mide contadores de la interfaz de la PC durante el intervalo. Estos contadores incluyen tráfico ajeno al monitor.

En la demo anterior, la referencia del 30/11/2026 fue **18,79 MiB de RAM residente y 0,01 % de CPU** con inspección y página abierta, sobre 24 muestras. Una nueva corrida de referencia del mismo binario Release, con consultas HTTP cada cinco segundos durante 120 segundos, midió **17,918 MiB de RAM residente mediana** y **78,125 ms de CPU acumulada**. Ambas son mediciones locales.

| Ejecución local de 120 s | RAM privada mediana | RAM residente mediana | CPU acumulada |
|---|---:|---:|---:|
| Demo Release consultada por HTTP | 8,504 MiB | 17,918 MiB | 78,125 ms |
| Monitor Release en primer plano, con HTTPS y consola cerrada | 3,602 MiB | 15,453 MiB | 31,250 ms |

En esta comparación, la memoria privada bajó 57,6 %, la residente 13,8 % y el tiempo de CPU 60 %. La medición se tomó en una PC de desarrollo. El proceso residente superó la meta inicial de 10 MiB y queda pendiente medir el escenario con la consola abierta.

La [colección de API y la guía de pruebas](https://github.com/arell-dev/TrazaLab/blob/main/docs/testing/README.md) están en el backend. La latencia se mide hasta el cambio visible en navegador y se informa por separado del tiempo que tarda el servidor en detectar la falta de comunicación.
