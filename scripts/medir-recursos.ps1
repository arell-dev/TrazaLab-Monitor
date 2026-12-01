param(
    [Parameter(Mandatory)]
    [ValidateNotNullOrEmpty()]
    [int[]]$IdProceso,
    [ValidateRange(5, 3600)]
    [int]$DuracionSegundos = 120,
    [ValidateRange(1, 60)]
    [int]$IntervaloSegundos = 1,
    [ValidateNotNullOrEmpty()]
    [string]$Escenario = "Monitor",
    [string]$InterfazRed,
    [string]$RutaJson
)

$ErrorActionPreference = 'Stop'

if (-not ('TrazaLab.MedicionProceso' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

namespace TrazaLab {
    public static class MedicionProceso {
        [StructLayout(LayoutKind.Sequential)]
        public struct Contadores {
            public ulong OperacionesLectura;
            public ulong OperacionesEscritura;
            public ulong OtrasOperaciones;
            public ulong BytesLeidos;
            public ulong BytesEscritos;
            public ulong OtrosBytes;
        }

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool GetProcessIoCounters(IntPtr proceso, out Contadores contadores);
    }
}
'@
}

function Leer-Procesos {
    $cpu = 0.0
    $residente = 0L
    $privada = 0L
    $lectura = 0L
    $escritura = 0L

    foreach ($proceso in $procesos) {
        $proceso.Refresh()
        if ($proceso.HasExited) {
            throw "Terminó el PID $($proceso.Id) durante la medición."
        }
        $cpu += $proceso.TotalProcessorTime.TotalMilliseconds
        $residente += $proceso.WorkingSet64
        $privada += $proceso.PrivateMemorySize64
        $contadores = [TrazaLab.MedicionProceso+Contadores]::new()
        if (-not [TrazaLab.MedicionProceso]::GetProcessIoCounters($proceso.Handle, [ref]$contadores)) {
            throw [System.ComponentModel.Win32Exception]::new()
        }
        $lectura += $contadores.BytesLeidos
        $escritura += $contadores.BytesEscritos
    }

    [pscustomobject]@{
        CpuMs = $cpu
        ResidenteMiB = $residente / 1MB
        PrivadaMiB = $privada / 1MB
        LecturaBytes = $lectura
        EscrituraBytes = $escritura
    }
}

function Medir-Percentil([double[]]$Valores, [double]$Percentil) {
    $ordenados = @($Valores | Sort-Object)
    $indice = [int][Math]::Ceiling($ordenados.Count * $Percentil) - 1
    $ordenados[$indice]
}

$procesos = @(Get-Process -Id ($IdProceso | Sort-Object -Unique))
$lecturas = [System.Collections.Generic.List[object]]::new()

try {
    if ($InterfazRed) {
        $redInicial = Get-NetAdapterStatistics -Name $InterfazRed
    }
    $reloj = [System.Diagnostics.Stopwatch]::StartNew()
    $inicio = Leer-Procesos
    $lecturas.Add($inicio)
    $siguiente = [Math]::Min($IntervaloSegundos, $DuracionSegundos) * 1000
    $limite = $DuracionSegundos * 1000

    while ($true) {
        $espera = [int][Math]::Ceiling($siguiente - $reloj.Elapsed.TotalMilliseconds)
        if ($espera -gt 0) {
            Start-Sleep -Milliseconds $espera
        }
        $lecturas.Add((Leer-Procesos))
        if ($siguiente -eq $limite) {
            break
        }
        $siguiente = [Math]::Min($siguiente + $IntervaloSegundos * 1000, $limite)
    }
    $reloj.Stop()
    $milisegundos = $reloj.Elapsed.TotalMilliseconds
    $final = $lecturas[$lecturas.Count - 1]
    $cpu = $final.CpuMs - $inicio.CpuMs
    $nucleos = [Math]::Max([Environment]::ProcessorCount, 1)
    $medicion = [ordered]@{
        Escenario = $Escenario
        Procesos = @($procesos.Id)
        DuracionSegundos = [Math]::Round($milisegundos / 1000, 3)
        Muestras = $lecturas.Count
        CpuAcumuladaMs = [Math]::Round($cpu, 4)
        CpuNormalizadaPorcentaje = [Math]::Round(100 * $cpu / $milisegundos / $nucleos, 6)
        RamResidenteMedianaMiB = [Math]::Round((Medir-Percentil $lecturas.ResidenteMiB 0.5), 3)
        RamResidenteP95MiB = [Math]::Round((Medir-Percentil $lecturas.ResidenteMiB 0.95), 3)
        RamResidentePicoMiB = [Math]::Round((Medir-Percentil $lecturas.ResidenteMiB 1.0), 3)
        RamPrivadaMedianaMiB = [Math]::Round((Medir-Percentil $lecturas.PrivadaMiB 0.5), 3)
        RamPrivadaPicoMiB = [Math]::Round((Medir-Percentil $lecturas.PrivadaMiB 1.0), 3)
        EntradaProcesoBytes = $final.LecturaBytes - $inicio.LecturaBytes
        SalidaProcesoBytes = $final.EscrituraBytes - $inicio.EscrituraBytes
    }
    if ($InterfazRed) {
        $redFinal = Get-NetAdapterStatistics -Name $InterfazRed
        $medicion.InterfazRed = $InterfazRed
        $medicion.RedEquipoRecibidosBytes = $redFinal.ReceivedBytes - $redInicial.ReceivedBytes
        $medicion.RedEquipoEnviadosBytes = $redFinal.SentBytes - $redInicial.SentBytes
    }
    if ($RutaJson) {
        $medicion | ConvertTo-Json | Set-Content -LiteralPath $RutaJson -Encoding UTF8
    }
    [pscustomobject]$medicion
} finally {
    foreach ($proceso in $procesos) {
        $proceso.Dispose()
    }
}
