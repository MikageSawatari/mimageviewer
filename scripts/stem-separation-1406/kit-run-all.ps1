# Times the stem separation models on this PC with DirectML. ASCII only.
# Writes only below -Out. Starts only the Python inside this folder and stops only that one.
param(
    [string]$Out = 'C:\miv-build\stem-1406\results',
    [string[]]$Models = @(
        'kim-fp16-safe-s4', 'small-fp16-safe-s4', 'kim-fp16-fp32-s4', 'small-fp16-fp32-s4', 'kim-fp32-plain-s4',
        'small-fp16-plain-s4', 'kim-fp16-safe-s1', 'small-fp16-safe-s1', 'small-fp32-plain-s4'),
    [ValidateSet('dml', 'cpu')][string]$Provider = 'dml',
    [int]$TimeoutSec = 160,
    [int]$RestSec = 15,
    [int]$TotalMinutes = 28,
    [switch]$ChecksOnly,
    [switch]$IgnoreBusy
)
$kit = $PSScriptRoot
$python = Join-Path $kit 'python\python.exe'
New-Item -ItemType Directory -Force $Out | Out-Null

function Get-Setting([scriptblock]$Block) { try { & $Block } catch { "unknown: $($_.Exception.Message)" } }
function Get-Busy {
    @(Get-Process mimageviewer*, ffmpeg, obs64, cargo, cargo-nextest, rustc, link, cl, cmake, ninja, python, vmwp, WindowsSandbox* -ErrorAction SilentlyContinue |
        ForEach-Object { $_.ProcessName } | Where-Object { $_ -ne 'mimageviewer-mcp' } | Sort-Object -Unique) -join ','
}
function Get-State {
    [ordered]@{
        time = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
        cpu_pct = Get-Setting { (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average }
        power_plan = Get-Setting { (powercfg /getactivescheme) -join ' ' }
        nvidia_smi = Get-Setting { (nvidia-smi '--query-gpu=name,driver_version,memory.total,memory.used,utilization.gpu,clocks.gr,power.draw,enforced.power.limit,temperature.gpu,pstate' '--format=csv,noheader') -join ' | ' }
        busy = Get-Busy
        top_cpu = Get-Setting { @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -ErrorAction Stop | Where-Object { $_.Name -notin '_Total', 'Idle' -and $_.PercentProcessorTime -ge 20 } | Sort-Object PercentProcessorTime -Descending | Select-Object -First 5 | ForEach-Object { "$($_.Name) $($_.PercentProcessorTime)" }) -join ',' }
    }
}

$busy = Get-Busy
if ($busy -and -not $IgnoreBusy) { "BUSY: $busy. Nothing was measured."; exit 2 }
$pc = [ordered]@{
    windows = Get-Setting { $o = Get-CimInstance Win32_OperatingSystem; "$($o.Caption) $($o.Version)" }
    cpu = Get-Setting { (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim() }
    ram_gb = Get-Setting { [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB) }
    gpus = Get-Setting { @(Get-CimInstance Win32_VideoController | ForEach-Object { "$($_.Name) $($_.DriverVersion)" }) }
    before = Get-State
    runs = @()
}
$started = Get-Date
foreach ($model in $Models) {
    $run = [ordered]@{ model = $model; exit = $null; seconds = 0 }
    if (((Get-Date) - $started).TotalMinutes + ($TimeoutSec / 60) -gt $TotalMinutes) {
        $run.exit = 'skipped: time limit'
    } else {
        $a = @('-I', '-B', '-X', 'utf8', "`"$kit\kit_bench.py`"", '--kit', "`"$kit`"", '--model', $model, '--out', "`"$Out`"", '--provider', $Provider)
        if ($ChecksOnly) { $a += '--checks-only' }
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $p = Start-Process -FilePath $python -ArgumentList $a -PassThru -NoNewWindow -RedirectStandardOutput "$Out\$model.out.txt" -RedirectStandardError "$Out\$model.err.txt"
        $null = $p.Handle  # keeps the exit code readable
        if ($p.WaitForExit($TimeoutSec * 1000)) { $p.WaitForExit(); $run.exit = $p.ExitCode }
        else { Stop-Process -Id $p.Id -Force; $run.exit = "stopped after $TimeoutSec s" }
        $run.seconds = [math]::Round($clock.Elapsed.TotalSeconds, 1)
        Get-Content "$Out\$model.out.txt" -ErrorAction SilentlyContinue
        Start-Sleep -Seconds $RestSec
    }
    "$model exit=$($run.exit) $($run.seconds)s"
    $run.after = Get-State
    $pc.runs += $run
    $pc | ConvertTo-Json -Depth 6 | Out-File -Encoding utf8 "$Out\pc.json"
}
Get-ChildItem $Out -Filter 'profile-*.json' | Remove-Item -Force
"finished in $([math]::Round(((Get-Date) - $started).TotalMinutes, 1)) min -> $Out"
