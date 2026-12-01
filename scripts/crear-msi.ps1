$ErrorActionPreference = 'Stop'

$raiz = Split-Path -Parent $PSScriptRoot
$manifiestoCargo = Get-Content -LiteralPath (Join-Path $raiz 'Cargo.toml') -Raw
if ($manifiestoCargo -notmatch '(?m)^version\s*=\s*"(?<version>\d+\.\d+\.\d+)"') {
    throw 'No se pudo leer la versión SemVer del paquete en Cargo.toml.'
}
$version = $Matches.version
$directorioInstaladores = Join-Path $raiz 'instalador'
$nombreInstalador = "TrazaLabMonitor-v$version-x64.msi"
$msiCompilado = Join-Path $raiz 'installer\bin\x64\Release\es-ES\TrazaLabMonitor.msi'
$msiDestino = Join-Path $directorioInstaladores $nombreInstalador

Push-Location $raiz
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) {
        throw 'Falló la compilación release del agente.'
    }

    dotnet build (Join-Path $raiz 'installer\TrazaLabMonitor.wixproj') --configuration Release -p:AgentVersion=$version
    if ($LASTEXITCODE -ne 0) {
        throw 'Falló la generación del paquete MSI.'
    }

    if (-not (Test-Path -LiteralPath $msiCompilado -PathType Leaf)) {
        throw "No se encontró el MSI generado en '$msiCompilado'."
    }

    New-Item -ItemType Directory -Path $directorioInstaladores -Force | Out-Null
    Copy-Item -LiteralPath $msiCompilado -Destination $msiDestino -Force
    $hash = (Get-FileHash -LiteralPath $msiDestino -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath "$msiDestino.sha256" -Value "$hash  $nombreInstalador" -Encoding ascii

    Write-Host "MSI local: $msiDestino"
    Write-Host "SHA-256: $hash"
} finally {
    Pop-Location
}
