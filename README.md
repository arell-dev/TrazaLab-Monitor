# TrazaLab Monitor

Agente de TrazaLab para Windows 10/11 x64. El servicio Windows registra observaciones del equipo y las envía a TrazaLab por HTTPS. El comando `trazalab` abre la consola del técnico. La aplicación se distribuye desde este proyecto Rust independiente.

## Instalar y vincular una PC

1. Registra la computadora y su ubicación institucional en TrazaLab. Como **Administrador**, entra en **Seguridad**, verifica la cuenta con tu passkey y genera un código de aprovisionamiento para el QR del equipo.
2. Compila `cargo build --release --locked` en Windows con el toolchain MSVC fijado en `rust-toolchain.toml`.
3. Desde PowerShell elevado, ejecuta el instalador e introduce el código cuando lo pida. Usa el origen HTTPS del portal, con un certificado válido para su host y reconocido por Windows.

   ```powershell
   .\scripts\instalar.ps1 -Url 'https://trazalab.ejemplo.edu' -Ejecutable '.\target\release\trazalab.exe'
   Get-Service TrazaLabMonitor
   ```

Usa `-PerfilCompartido` si los técnicos comparten la cuenta de Windows. En ese modo la sesión de consola se mantiene mientras la ventana está abierta. El servicio de Windows conserva su identidad de instalación y sigue reportando tras cerrar la consola.

## Usar la consola

1. En **Seguridad** del portal oficial, como Administrador, Técnico de Soporte o Técnico de Laboratorio, verifica tu cuenta y genera un **código de consola**. Es de un uso y vence en una hora. Genera otro código para iniciar sesión en otra PC.
2. Ejecuta `trazalab` en una nueva terminal. Ingresa tu correo y código. La consola presenta el equipo vinculado, su ubicación y los recursos del agente.
3. En el menú puedes revisar componentes detectados, ver eventos de Windows, comprobar la conexión a TrazaLab y activar o finalizar el modo mantenimiento. Usa `/logout` para cerrar la sesión recordada de ese perfil Windows.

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
| Código, serie, modelo y ubicación | Catálogo del equipo vinculado en TrazaLab. |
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
