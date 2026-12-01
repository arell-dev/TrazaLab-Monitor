[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$Url,

    [string]$Ejecutable = (Join-Path $PSScriptRoot '..\target\release\trazalab.exe'),

    [switch]$PerfilCompartido
)

$ErrorActionPreference = 'Stop'
$identidad = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identidad)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Abre PowerShell como administrador para instalar TrazaLab Monitor.'
}

$nombre = 'TrazaLabMonitor'
if (Get-Service -Name $nombre -ErrorAction SilentlyContinue) {
    throw "El servicio $nombre ya existe. Conserva su instalacion o sigue el procedimiento de actualizacion."
}

$origen = (Resolve-Path -LiteralPath $Ejecutable).Path
$binarios = Join-Path $env:ProgramFiles $nombre
$datos = Join-Path $env:ProgramData $nombre
$binario = Join-Path $binarios 'trazalab.exe'

foreach ($ruta in @($binarios, $datos)) {
    if (Test-Path -LiteralPath $ruta) {
        $directorio = Get-Item -LiteralPath $ruta -Force
        if (-not $directorio.PSIsContainer -or ($directorio.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "La ruta no es un directorio local normal: $ruta"
        }
    } else {
        New-Item -ItemType Directory -Path $ruta | Out-Null
    }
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

Establecer-PermisosDirectorio -Ruta $datos
Establecer-PermisosDirectorio -Ruta $binarios -SoloLectura
Copy-Item -LiteralPath $origen -Destination $binario -Force

$cuenta = [PSCredential]::new('NT AUTHORITY\LocalService', [Security.SecureString]::new())
New-Service -Name $nombre -DisplayName 'TrazaLab Monitor' -BinaryPathName ('"{0}" --servicio' -f $binario) -Credential $cuenta -StartupType Manual | Out-Null

try {
    & sc.exe sidtype $nombre unrestricted
    if ($LASTEXITCODE -ne 0) {
        throw 'No se pudo configurar la identidad del servicio.'
    }
    $sidServicio = [Security.Principal.NTAccount]::new('NT SERVICE', $nombre).Translate([Security.Principal.SecurityIdentifier])
    Establecer-PermisosDirectorio -Ruta $datos -SidServicio $sidServicio
    Establecer-PermisosDirectorio -Ruta $binarios -SidServicio $sidServicio -SoloLectura
    $argumentos = @('--aprovisionar', $Url)
    if ($PerfilCompartido) {
        $argumentos += '--perfil-compartido'
    }
    & $binario @argumentos
    if ($LASTEXITCODE -ne 0) {
        throw 'No se completo la vinculacion en TrazaLab.'
    }
    Set-Service -Name $nombre -StartupType Automatic
    Start-Service -Name $nombre

    $rutas = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $segmentos = @($rutas -split ';' | Where-Object { $_ })
    if ($segmentos -notcontains $binarios) {
        [Environment]::SetEnvironmentVariable('Path', (($segmentos + $binarios) -join ';'), 'Machine')
    }
    if (($env:Path -split ';') -notcontains $binarios) {
        $env:Path += ";$binarios"
    }
    Write-Host 'Servicio activo. Ejecuta trazalab para abrir la consola.'
} catch {
    $falla = $_
    Stop-Service -Name $nombre -ErrorAction SilentlyContinue
    & sc.exe delete $nombre | Out-Null
    throw $falla
}
