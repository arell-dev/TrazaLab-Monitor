$ErrorActionPreference = 'Stop'

$identidad = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identidad)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host 'Para registrar el servicio y proteger sus datos, Windows solicitara permisos de administrador.'
    Write-Host 'No se descarga otro programa: esta ventana forma parte de TrazaLab Monitor.'
    $argumentos = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
    Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -Verb RunAs -ArgumentList $argumentos
    exit
}

$nombreServicio = 'TrazaLabMonitor'
$directorioBinarios = Split-Path -Parent $PSCommandPath
$ejecutable = Join-Path $directorioBinarios 'trazalab.exe'
$directorioDatos = Join-Path $env:ProgramData $nombreServicio
$configuracion = Join-Path $directorioDatos 'instalacion.bin'

function Establecer-PermisosDirectorio {
    param(
        [string]$Ruta,
        [Security.Principal.SecurityIdentifier]$SidServicio,
        [switch]$SoloLectura
    )

    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetAccessRuleProtection($true, $false)
    $herencia = [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit'
    $propagacion = [Security.AccessControl.PropagationFlags]::None
    $permitir = [Security.AccessControl.AccessControlType]::Allow
    $administradores = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
    $sistema = [Security.Principal.SecurityIdentifier]::new('S-1-5-18')
    $acl.SetOwner($administradores)
    foreach ($sid in @($administradores, $sistema)) {
        $regla = [Security.AccessControl.FileSystemAccessRule]::new($sid, 'FullControl', $herencia, $propagacion, $permitir)
        $acl.AddAccessRule($regla)
    }
    if ($SoloLectura) {
        $usuarios = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')
        $regla = [Security.AccessControl.FileSystemAccessRule]::new($usuarios, 'ReadAndExecute', $herencia, $propagacion, $permitir)
        $acl.AddAccessRule($regla)
    }
    if ($SidServicio) {
        $permiso = if ($SoloLectura) { 'ReadAndExecute' } else { 'Modify' }
        $regla = [Security.AccessControl.FileSystemAccessRule]::new($SidServicio, $permiso, $herencia, $propagacion, $permitir)
        $acl.AddAccessRule($regla)
    }
    Set-Acl -LiteralPath $Ruta -AclObject $acl
}

try {
    Write-Host ''
    Write-Host 'TrazaLab Monitor - vinculacion de una PC'
    Write-Host 'El servicio aun esta detenido. Completa el alta antes de iniciar el monitoreo.'
    Write-Host "Datos protegidos y cola local: $directorioDatos"
    Write-Host ''

    if (-not (Get-Service -Name $nombreServicio -ErrorAction SilentlyContinue)) {
        throw 'Instala TrazaLab Monitor antes de vincular esta PC.'
    }
    if (Test-Path -LiteralPath $configuracion) {
        throw 'Esta PC ya esta vinculada. No se reemplazo su identidad ni su cola local.'
    }

    $url = Read-Host 'Origen HTTPS del portal TrazaLab (indicado por tu institución)'
    $origen = [Uri]::Empty
    if (-not [Uri]::TryCreate($url, [UriKind]::Absolute, [ref]$origen) -or $origen.Scheme -ne 'https') {
        throw 'Indica el origen HTTPS valido del portal TrazaLab.'
    }

    if (-not (Test-Path -LiteralPath $directorioDatos)) {
        New-Item -ItemType Directory -Path $directorioDatos | Out-Null
    }

    & (Join-Path $env:SystemRoot 'System32\sc.exe') sidtype $nombreServicio unrestricted
    if ($LASTEXITCODE -ne 0) {
        throw 'No se pudo habilitar la identidad SID del servicio.'
    }
    $sidServicio = [Security.Principal.NTAccount]::new('NT SERVICE', $nombreServicio).Translate([Security.Principal.SecurityIdentifier])
    Establecer-PermisosDirectorio -Ruta $directorioBinarios -SidServicio $sidServicio -SoloLectura
    Establecer-PermisosDirectorio -Ruta $directorioDatos -SidServicio $sidServicio

    Write-Host ''
    Write-Host 'El agente consultara por WMI la serie, el fabricante y el modelo.'
    Write-Host 'Confirma los datos detectados o corrige los campos antes del envio.'
    Write-Host 'Cuando se solicite el codigo, pega el codigo de alta de PC de Seguridad (Ctrl+V).'
    Write-Host 'No uses aqui el codigo de consola: ese se solicita despues al abrir trazalab.'
    Write-Host ''

    & $ejecutable --aprovisionar ($origen.GetLeftPart([UriPartial]::Authority))
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $configuracion)) {
        throw 'No se completo el alta. El servicio permanece detenido.'
    }

    Set-Service -Name $nombreServicio -StartupType Automatic
    Start-Service -Name $nombreServicio
    Write-Host ''
    Write-Host 'Alta completada. El servicio TrazaLab Monitor inicio correctamente.' -ForegroundColor Green
    Write-Host 'Para la CLI, abre una terminal nueva y ejecuta trazalab. Se pedira tu correo y un codigo de consola distinto.'
} catch {
    Write-Host ''
    Write-Host "No se completo la vinculacion: $($_.Exception.Message)" -ForegroundColor Red
} finally {
    Write-Host ''
    Read-Host 'Presiona Enter para cerrar esta ventana' | Out-Null
}
