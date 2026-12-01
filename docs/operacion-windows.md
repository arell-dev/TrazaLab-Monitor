# Operación de TrazaLab Monitor en Windows

Estado documentado el 01/12/2026. El agente está en beta `0.0.10`. La compilación local y las pruebas automatizadas no equivalen a una instalación piloto.

## Cómo funciona

- `trazalab.exe --servicio` se registra como servicio de Windows `TrazaLabMonitor` bajo `LocalService`. Solo envía solicitudes salientes por HTTPS; no abre un puerto ni accede directamente a PostgreSQL.
- MSI instala los binarios en una carpeta protegida bajo `Program Files`. La configuración, la cola y los secretos DPAPI quedan en `%ProgramData%\TrazaLabMonitor`; su ACL permite acceso a Administradores, SYSTEM y al SID del servicio según la operación.
- Después de vincular una instalación, el servicio queda en inicio automático. Antes de completar el vínculo, MSI lo deja detenido y en inicio manual.
- `trazalab.exe` sin argumentos abre la CLI. La CLI se comunica con el servicio por una tubería local y usa un código temporal emitido desde Seguridad para la sesión del técnico.
- El servicio conserva eventos en una cola local acotada y reintenta el envío. El backend deduplica por UUID. Una pérdida de señal significa «sin comunicación», no demuestra que la PC esté apagada.

## Alta y vinculación

### PC nueva

1. En la instancia de TrazaLab con backend V16/V17, un Administrador con verificación reciente abre Seguridad y autoriza un aula con el modal Torre → Piso → Aula. Cada código autoriza una instalación, se usa una vez y vence en 15 minutos.
2. Instala el MSI. La pantalla de opciones muestra la carpeta protegida para los binarios y la ruta fija `%ProgramData%\TrazaLabMonitor` para configuración y cola. La casilla PATH aparece marcada por defecto y se puede desmarcar. La instalación incluye el servicio y la CLI.
3. Abre **Vincular TrazaLab Monitor** desde Inicio. La ventana de PowerShell pertenece al instalador; no descarga otro programa. El script explica el permiso UAC y pide el origen HTTPS del portal (sin `/usuarios/login` ni una ruta de API).
4. El agente consulta `Win32_BIOS.SerialNumber` y `Win32_ComputerSystem.Manufacturer/Model`; muestra los datos para confirmación o corrección. Si WMI no devuelve un valor válido, permite ingresarlo.
5. Pega el **código de alta de PC** de Seguridad con `Ctrl+V` y presiona Enter. La entrada se mantiene oculta y aparece la confirmación `[pegado y oculto]`. Si el portapapeles no tiene texto, puedes escribirlo manualmente. Es de un solo uso y vence en 15 minutos; no uses el código de consola en este paso.
6. El backend verifica el código, la serie única y los datos requeridos, asigna el siguiente QR `PC-nnn` de manera transaccional y vincula la PC con el aula autorizada. No se debe forzar el QR en el MSI ni calcularlo localmente.
7. El script protege las carpetas, habilita el SID del servicio, almacena la configuración protegida y arranca el servicio. Si hay un error, la ventana permanece abierta para mostrarlo.

### PC ya registrada

En Seguridad busca la PC por ubicación y QR y emite un código de aprovisionamiento para esa computadora. Al vincular, se reemplaza la identidad de instalación anterior de ese QR. Usa este flujo solo para la PC existente correcta.

### Prueba prevista de la laptop

La asignación solicitada es **PC-002, aula A0301**. El backend debe confirmar el QR que realmente reserva; si devuelve otro, detén la vinculación y revisa el catálogo en vez de modificar el código a mano. A fecha de este documento, V16/V17 están en la rama local `feature/monitor-alta-equipos` del backend, y no están desplegadas en la instancia HTTPS publicada. No emitir el código ni enrolar esa laptop en producción hasta integrar y desplegar esas migraciones y comprobar el QR disponible.

## Compilar el MSI

Requisitos: Windows x64, Rust con target `x86_64-pc-windows-msvc` y herramientas de enlace MSVC, .NET SDK y conexión para restaurar el paquete WiX fijado en `installer/TrazaLabMonitor.wixproj` (WiX Toolset/UI 5.0.2).

Desde la raíz del repositorio:

```powershell
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
.\scripts\crear-msi.ps1
```

El script compila `trazalab.exe` con `--release --locked`, compila el MSI x64 con la versión tomada de `Cargo.toml`, y copia el instalador a `./instalador/`:

```text
instalador/TrazaLabMonitor-v0.0.10-x64.msi
instalador/TrazaLabMonitor-v0.0.10-x64.msi.sha256
```

`./instalador/` está excluida por `.gitignore` y no se incluye en commits ni en el remoto. El hash permite comprobar que la copia no cambió; **no sustituye la firma del editor**. El MSI local actual aparece como `NotSigned` en `Get-AuthenticodeSignature`, así que úsalo solo para el ensayo local autorizado.

```powershell
$msi = Get-ChildItem .\instalador\TrazaLabMonitor-*.msi | Sort-Object LastWriteTime -Descending | Select-Object -First 1
Get-FileHash -LiteralPath $msi.FullName -Algorithm SHA256
Get-AuthenticodeSignature -FilePath $msi.FullName | Select-Object Status, StatusMessage
```

### Generar una versión nueva

1. Actualiza la versión SemVer en `Cargo.toml` y sincroniza el registro del paquete raíz en `Cargo.lock` con una compilación sin `--locked`; revisa que no entren cambios de dependencias inesperados.
2. Ejecuta formato, pruebas y Clippy. Confirma que `Cargo.toml` y `Cargo.lock` reportan la misma versión.
3. Ejecuta `scripts/crear-msi.ps1`. El MSI mantiene el `UpgradeCode` y declara `MajorUpgrade`; requiere una prueba de instalación/actualización con conservación de `%ProgramData%` antes de distribuirlo.
4. Firma el ejecutable y el MSI con el certificado Authenticode de la organización. La clave privada no va en este repositorio ni en la laptop.

## Instalar y comprobar

Para una instalación local con interfaz y registro MSI:

```powershell
$msi = (Get-ChildItem .\instalador\TrazaLabMonitor-*.msi | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
$registro = Join-Path $env:TEMP 'TrazaLabMonitor-install.log'
Start-Process msiexec.exe -Verb RunAs -Wait -ArgumentList @('/i', "`"$msi`"", '/l*v', "`"$registro`"")
```

El asistente muestra el destino de binarios y, en la misma pantalla, `%ProgramData%\TrazaLabMonitor` para la configuración y la cola. Ya no presenta la selección de funciones con iconos: instala servicio y CLI, y ofrece una casilla **Agregar `trazalab` al PATH del sistema** marcada por defecto. Desmárcala para no modificar PATH. La configuración y los datos no se guardan en la carpeta de binarios. El MSI no vincula la PC ni inicia la captura antes de la autorización.

Después de abrir **Vincular TrazaLab Monitor** y completar el alta:

```powershell
Get-Service TrazaLabMonitor
sc.exe qc TrazaLabMonitor
trazalab --version
trazalab --help
trazalab
```

Si se dejó marcada PATH, abre una terminal nueva para ejecutar `trazalab`. Si se desmarcó, ejecuta `trazalab.exe` desde la carpeta elegida. En la CLI pega el **código de consola** con `Ctrl+V` y presiona Enter; también permanece oculto. Ese código dura 60 minutos y abre la sesión técnica. Para el alta de PC se usa el código distinto de 15 minutos. La primera vinculación real de la laptop todavía no se ha ejecutado.

Para diagnosticar instalación conserva el log indicado y registra el estado del servicio, la versión, el resultado de WMI y la respuesta del backend sin copiar códigos de autorización, tokens ni números de serie a incidencias o capturas.

## Pruebas y evidencia

Validación local registrada para el ajuste del 01/12/2026: 9 pruebas Rust aprobadas; `cargo fmt`, Clippy, build release y creación del MSI x64 aprobados. WiX compiló con cero advertencias y errores; la tabla del MSI confirma la transición del asistente, la ruta de datos, el PATH marcado por defecto y la condición que controla su instalación. Los scripts PowerShell se analizaron sin errores. `mvnw.cmd --batch-mode verify` aprobó 109 pruebas con PostgreSQL 16.15 y Testcontainers. No se ha instalado el MSI corregido, ni se ha probado el pegado nativo en una sesión Windows, un upgrade, el servicio en la laptop o un piloto Windows 10/11. El MSI sigue sin firma Authenticode.

Para validar el backend y el contrato del enrolamiento, desde `Proyecto/trazalab` ejecuta:

```powershell
.\mvnw.cmd --batch-mode -Dtest=MonitorIntegracionTest test
.\mvnw.cmd --batch-mode verify
```

Antes de llamar piloto a una prueba comprueba instalación limpia, WMI en hardware real, servicio automático tras vincular, parada/reinicio, TLS con certificado confiable, cola y reenvío tras desconexión, duplicados, serial duplicada, actualización mayor, preservación y recuperación de `%ProgramData%`, desinstalación y compatibilidad Windows 10/11. Distingue casos diseñados de pruebas ejecutadas. La guía de API del backend está en `Proyecto/trazalab/docs/arquitectura/Monitor-Windows.md` y `Proyecto/trazalab/docs/testing/README.md`.

## Envío de actualizaciones

El agente **no tiene un comprobador automático, manifiesto de versiones ni canal de Releases configurado**. Un push a GitHub no instala ni actualiza el agente. El mecanismo actual es compilar un MSI nuevo, firmarlo, probarlo y distribuirlo manualmente a través del canal institucional aprobado; el administrador ejecuta el MSI y autoriza UAC. Aunque WiX declara `MajorUpgrade`, la sustitución y conservación de datos aún deben comprobarse en una máquina de ensayo.

Cuando se autorice una publicación: integra el código en `main`, espera CI verde, genera y valida el MSI, firma ejecutable e instalador, crea la Release correspondiente y adjunta el MSI firmado, SHA-256 y notas de cambios. No publiques el artefacto local sin firma. El repositorio del agente no tiene actualmente un flujo de Release; no se ha creado ninguna etiqueta.

Política acordada para un futuro comprobador: recomendar siempre la actualización, permitir posponer las ordinarias y exigir las de seguridad y funciones, con UAC manual hasta disponer de administración central. Esa política todavía no está aplicada en el código. Coordina cambios de contrato con el backend; el backend se despliega de forma independiente mediante `Proyecto/trazalab/deploy/publicacion/README.md`.
