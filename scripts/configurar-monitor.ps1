$ErrorActionPreference = 'Stop'

$identidad = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identidad)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    $argumentos = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
    Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -Verb RunAs -ArgumentList $argumentos
    exit
}

$nombreServicio = 'TrazaLabMonitor'
$directorioBinarios = Split-Path -Parent $PSCommandPath
$ejecutable = Join-Path $directorioBinarios 'trazalab.exe'
$directorioDatos = Join-Path $env:ProgramData $nombreServicio
$configuracion = Join-Path $directorioDatos 'instalacion.bin'

if (-not (Get-Service -Name $nombreServicio -ErrorAction SilentlyContinue)) {
    throw 'Instala TrazaLab Monitor antes de vincular esta PC.'
}
if (Test-Path -LiteralPath $configuracion) {
    throw 'Esta PC ya está vinculada. No se reemplazó su identidad ni su cola local.'
}

$url = Read-Host 'Origen HTTPS del portal TrazaLab'
$origen = [Uri]::Empty
if (-not [Uri]::TryCreate($url, [UriKind]::Absolute, [ref]$origen) -or $origen.Scheme -ne 'https') {
    throw 'Indica el origen HTTPS válido del portal TrazaLab.'
}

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

& $ejecutable --aprovisionar ($origen.GetLeftPart([UriPartial]::Authority))
if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $configuracion)) {
    throw 'No se completó el alta. El servicio permanece detenido.'
}

Set-Service -Name $nombreServicio -StartupType Automatic
Start-Service -Name $nombreServicio
Write-Host 'PC vinculada. El servicio TrazaLab Monitor inició correctamente.'
