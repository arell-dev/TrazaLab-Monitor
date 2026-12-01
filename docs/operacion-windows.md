# Operación de TrazaLab Monitor en Windows

Estado documentado el 01/12/2026. El agente está en beta `0.0.2`. La compilación local y las pruebas automatizadas no equivalen a una instalación piloto.

## Cómo funciona

- `trazalab.exe --servicio` se registra como servicio de Windows `TrazaLabMonitor` bajo `LocalService`. Solo envía solicitudes salientes por HTTPS; no abre un puerto ni accede directamente a PostgreSQL.
- MSI instala los binarios en una carpeta protegida bajo `Program Files`. La configuración, la cola y los secretos DPAPI quedan en `%ProgramData%\TrazaLabMonitor`; su ACL permite acceso a Administradores, SYSTEM y al SID del servicio según la operación.
- Después de vincular una instalación, el servicio queda en inicio automático. Antes de completar el vínculo, MSI lo deja detenido y en inicio manual.
- `trazalab.exe` sin argumentos abre la CLI. La CLI se comunica con el servicio por una tubería local y usa un código temporal emitido desde Seguridad para la sesión del técnico.
- El servicio conserva eventos en una cola local acotada y reintenta el envío. El backend deduplica por UUID. Una pérdida de señal significa «sin comunicación», no demuestra que la PC esté apagada.

## Alta y vinculación

### PC nueva

1. En la instancia de TrazaLab con backend V16/V17, un Administrador con verificación reciente abre Seguridad y autoriza un aula con el modal Torre → Piso → Aula. Cada código autoriza una instalación, se usa una vez y vence en 15 minutos.
2. Instala el MSI y abre **Vincular TrazaLab Monitor** desde Inicio. El script solicita UAC y el origen HTTPS del portal, por ejemplo `https://d1uf8hl2efayr4.cloudfront.net` (sin `/usuarios/login` ni una ruta de API).
3. Ingresa el código de alta. La CLI consulta `Win32_BIOS.SerialNumber` y `Win32_ComputerSystem.Manufacturer/Model`; muestra cada dato para confirmación o corrección. Si WMI no devuelve un valor válido, permite ingresarlo.
4. El backend verifica el código, la serie única y los datos requeridos, asigna el siguiente QR `PC-nnn` de manera transaccional y vincula la PC con el aula autorizada. No se debe forzar el QR en el MSI ni calcularlo localmente.
5. El script protege las carpetas, habilita el SID del servicio, almacena la configuración protegida y arranca el servicio.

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
instalador/TrazaLabMonitor-v0.0.2-x64.msi
instalador/TrazaLabMonitor-v0.0.2-x64.msi.sha256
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

En el asistente, elige la ruta protegida y activa **Agregar `trazalab` al PATH** solo si quieres usar la CLI desde cualquier terminal nueva. El MSI instala el servicio, pero no lo vincula automáticamente ni inicia la captura antes de la autorización.

Después de abrir **Vincular TrazaLab Monitor** y completar el alta:

```powershell
Get-Service TrazaLabMonitor
sc.exe qc TrazaLabMonitor
trazalab --version
trazalab --help
trazalab
```

Si no se eligió PATH, ejecuta `trazalab.exe` desde la carpeta elegida en el asistente. Cierra y abre la terminal después de modificar el PATH. La primera vinculación real de la laptop todavía no se ha ejecutado.

Para diagnosticar instalación conserva el log indicado y registra el estado del servicio, la versión, el resultado de WMI y la respuesta del backend sin copiar códigos de autorización, tokens ni números de serie a incidencias o capturas.

## Pruebas y evidencia

Validación local registrada para esta versión: 7 pruebas Rust aprobadas; `cargo fmt --check`, Clippy y build release aprobados. El backend en el otro repositorio aprobó 109 pruebas con PostgreSQL 16.15 y Testcontainers. No se ha hecho una instalación MSI, un upgrade, una medición del servicio en la laptop ni un piloto Windows 10/11.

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
