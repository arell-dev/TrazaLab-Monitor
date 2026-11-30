param(
    [ValidateRange(5, 3600)]
    [int]$DuracionSegundos = 120,
    [ValidateRange(1, 60)]
    [int]$IntervaloSegundos = 5,
    [ValidateNotNullOrEmpty()]
    [string]$Escenario = "Muestra local",
    [ValidateRange(0, 2147483647)]
    [int]$IdProceso = 0
)

$ErrorActionPreference = "Stop"
$procesadoresLogicos = [math]::Max([int]$env:NUMBER_OF_PROCESSORS, 1)
$sistemaOperativo = Get-CimInstance Win32_OperatingSystem
$memoriaTotalBytes = [double]$sistemaOperativo.TotalVisibleMemorySize * 1024
$cantidadMuestras = [math]::Ceiling($DuracionSegundos / $IntervaloSegundos)
$observaciones = [System.Collections.Generic.List[object]]::new()
$cpuAcumuladaAnterior = $null
$instanteCpuAnterior = $null

for ($indice = 0; $indice -lt $cantidadMuestras; $indice++) {
    $cronometro = [System.Diagnostics.Stopwatch]::StartNew()
    $cpuEquipo = Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -Filter "Name='_Total'"
    $memoria = Get-CimInstance Win32_PerfFormattedData_PerfOS_Memory
    $disco = Get-CimInstance Win32_PerfFormattedData_PerfDisk_PhysicalDisk -Filter "Name='_Total'"
    $interfaces = @(Get-CimInstance Win32_PerfFormattedData_Tcpip_NetworkInterface)
    $motoresGpu = @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue)
    $proceso = $null
    $contadoresProceso = $null

    if ($IdProceso -gt 0) {
        $proceso = Get-Process -Id $IdProceso -ErrorAction SilentlyContinue
        $contadoresProceso = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $IdProceso" -ErrorAction SilentlyContinue
    }

    $usoGpuEquipo = $null
    $usoGpuProceso = $null
    if ($motoresGpu.Count -gt 0) {
        $usoGpuEquipo = ($motoresGpu | Measure-Object -Property UtilizationPercentage -Maximum).Maximum

        if ($IdProceso -gt 0) {
            $prefijoProceso = "pid_${IdProceso}_"
            $motoresProceso = @($motoresGpu | Where-Object { $_.Name -like "$prefijoProceso*" })
            if ($motoresProceso.Count -gt 0) {
                $usoGpuProceso = ($motoresProceso | Measure-Object -Property UtilizationPercentage -Maximum).Maximum
            }
        }
    }

    $redRecibida = ($interfaces | Measure-Object -Property BytesReceivedPersec -Sum).Sum
    $redEnviada = ($interfaces | Measure-Object -Property BytesSentPersec -Sum).Sum
    $instanteCpu = [DateTime]::UtcNow
    $cpuProcesoNormalizada = $null
    $memoriaProcesoBytes = $null
    $lecturaProceso = $null
    $escrituraProceso = $null

    if ($null -ne $proceso) {
        $cpuAcumuladaActual = [double]$proceso.CPU
        if ($null -ne $cpuAcumuladaAnterior -and $null -ne $instanteCpuAnterior -and $cpuAcumuladaActual -ge $cpuAcumuladaAnterior) {
            $duracionCpu = ($instanteCpu - $instanteCpuAnterior).TotalSeconds
            if ($duracionCpu -gt 0) {
                $cpuProcesoNormalizada = 100 * ($cpuAcumuladaActual - $cpuAcumuladaAnterior) / $duracionCpu / $procesadoresLogicos
            }
        }
        $cpuAcumuladaAnterior = $cpuAcumuladaActual
        $instanteCpuAnterior = $instanteCpu
        $memoriaProcesoBytes = [double]$proceso.WorkingSet64
        if ($null -ne $contadoresProceso) {
            $lecturaProceso = [double]$contadoresProceso.IOReadBytesPersec
            $escrituraProceso = [double]$contadoresProceso.IOWriteBytesPersec
        }
    }

    $observaciones.Add([pscustomobject]@{
        CpuEquipoPct = [double]$cpuEquipo.PercentProcessorTime
        GpuEquipoPct = $usoGpuEquipo
        RamEquipoPct = 100 * (1 - [double]$memoria.AvailableBytes / $memoriaTotalBytes)
        DiscoLecturaBytesSeg = [double]$disco.DiskReadBytesPersec
        DiscoEscrituraBytesSeg = [double]$disco.DiskWriteBytesPersec
        RedRecibidaBytesSeg = [double]$redRecibida
        RedEnviadaBytesSeg = [double]$redEnviada
        CpuProcesoPct = $cpuProcesoNormalizada
        GpuProcesoPct = $usoGpuProceso
        RamProcesoBytes = $memoriaProcesoBytes
        LecturaProcesoBytesSeg = $lecturaProceso
        EscrituraProcesoBytesSeg = $escrituraProceso
    })

    $cronometro.Stop()
    $esperaMilisegundos = [int](1000 * ($IntervaloSegundos - $cronometro.Elapsed.TotalSeconds))
    if ($esperaMilisegundos -gt 0) {
        Start-Sleep -Milliseconds $esperaMilisegundos
    }

    if (($indice + 1) % 6 -eq 0) {
        Write-Progress -Activity "Midiendo recursos" -Status "${Escenario}: $($indice + 1) de $cantidadMuestras muestras" -PercentComplete (100 * ($indice + 1) / $cantidadMuestras)
    }
}

Write-Progress -Activity "Midiendo recursos" -Completed
$campos = @(
    @{ Nombre = "CPU del equipo (%)"; Campo = "CpuEquipoPct" },
    @{ Nombre = "GPU del equipo (%)"; Campo = "GpuEquipoPct" },
    @{ Nombre = "RAM del equipo (%)"; Campo = "RamEquipoPct" },
    @{ Nombre = "Disco lectura (MB/s)"; Campo = "DiscoLecturaBytesSeg"; Escala = 1000000 },
    @{ Nombre = "Disco escritura (MB/s)"; Campo = "DiscoEscrituraBytesSeg"; Escala = 1000000 },
    @{ Nombre = "Red recibida (MB/s)"; Campo = "RedRecibidaBytesSeg"; Escala = 1000000 },
    @{ Nombre = "Red enviada (MB/s)"; Campo = "RedEnviadaBytesSeg"; Escala = 1000000 },
    @{ Nombre = "CPU del proceso (%)"; Campo = "CpuProcesoPct" },
    @{ Nombre = "GPU del proceso (%)"; Campo = "GpuProcesoPct" },
    @{ Nombre = "RAM del proceso (MiB)"; Campo = "RamProcesoBytes"; Escala = 1048576 },
    @{ Nombre = "E/S lectura del proceso (MB/s)"; Campo = "LecturaProcesoBytesSeg"; Escala = 1000000 },
    @{ Nombre = "E/S escritura del proceso (MB/s)"; Campo = "EscrituraProcesoBytesSeg"; Escala = 1000000 }
)

$resumen = foreach ($campo in $campos) {
    $valores = @($observaciones | ForEach-Object { $_.($campo.Campo) } | Where-Object { $null -ne $_ })
    if ($valores.Count -eq 0) {
        $promedio = "No disponible"
    } else {
        $escala = if ($campo.ContainsKey("Escala")) { [double]$campo.Escala } else { 1.0 }
        $promedio = [math]::Round((($valores | Measure-Object -Average).Average / $escala), 3)
    }

    [pscustomobject]@{
        Escenario = $Escenario
        Muestras = $observaciones.Count
        Metrica = $campo.Nombre
        Promedio = $promedio
    }
}

$resumen | Format-Table -AutoSize
