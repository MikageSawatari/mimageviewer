# Times the separation written in Rust, with the memory it uses, on the sub-PC. ASCII only. Sounds are never played.
# Starts only the test exe inside this folder and stops only that one. Writes only below -Out.
param(
    [string]$Out = "$PSScriptRoot\..\results",
    [int]$Rounds = 3,
    [int]$PumpSecs = 10,
    [int]$TimeoutSec = 900
)
$ErrorActionPreference = 'Stop'
$busy = @(Get-Process mimageviewer*, ffmpeg, obs64, cargo, cargo-nextest, rustc, link, cl, cmake, vmwp, WindowsSandbox* -ErrorAction SilentlyContinue |
    ForEach-Object { $_.ProcessName } | Where-Object { $_ -ne 'mimageviewer-mcp' } | Sort-Object -Unique) -join ','
# A resident 'scrapling.exe mcp' helper of the user's own Claude is idle and may stay; any other python counts as busy.
$py = @(Get-CimInstance Win32_Process -Filter "Name='python.exe' OR Name='pythonw.exe'" | Where-Object { $_.CommandLine -notmatch 'scrapling\S*\s+mcp' })
if ($py) { $busy = (@($busy) + 'python' | Where-Object { $_ }) -join ',' }
if ($busy) { "BUSY: $busy. Nothing was measured."; exit 2 }
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path -LiteralPath $Out).Path
$exe = "$PSScriptRoot\stemtest.exe"
$log = "$Out\stem-times.txt"
function Write-Line([string]$Text) { $Text | Out-File -Encoding utf8 -Append $log; $Text }
function Get-Smi { (nvidia-smi '--query-gpu=name,driver_version,memory.total,memory.used,utilization.gpu,clocks.gr,temperature.gpu' '--format=csv,noheader') -join ' | ' }

# Runs one test and polls the GPU memory and the RAM of its process. Returns the exit code.
function Invoke-Test([string]$Label, [string]$Test, [int]$Limit = $TimeoutSec) {
    $files = "$Out\$Label"
    $a = @($Test, '--exact', '--ignored', '--nocapture')
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process -FilePath $exe -ArgumentList $a -WorkingDirectory $PSScriptRoot -PassThru -NoNewWindow -RedirectStandardOutput "$files.out.txt" -RedirectStandardError "$files.err.txt"
    $null = $p.Handle
    # 64-bit: a 32-bit start value makes Max throw above 2 GB.
    [long]$dedicated = 0; [long]$shared = 0; [long]$ram = 0; $samples = 0; $code = 'stopped: time limit'
    try {
        while (-not $p.HasExited -and $clock.Elapsed.TotalSeconds -lt $Limit) {
            # The peak cannot be read once the process has ended.
            try { $p.Refresh(); $ram = [math]::Max($ram, [long]$p.PeakWorkingSet64) } catch { }
            $rows = @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -Filter "Name LIKE 'pid[_]$($p.Id)[_]%'" -ErrorAction SilentlyContinue)
            if ($rows) {
                $samples++
                $dedicated = [math]::Max($dedicated, [long]($rows | Measure-Object DedicatedUsage -Sum).Sum)
                $shared = [math]::Max($shared, [long]($rows | Measure-Object SharedUsage -Sum).Sum)
            }
            Start-Sleep -Milliseconds 100
        }
        if ($p.HasExited) { $p.WaitForExit(); $code = $p.ExitCode }
    } finally {
        # Also after an error or Ctrl+C: stop only the process started above.
        if (-not $p.HasExited) { $p.Kill(); $p.WaitForExit() }
    }
    Get-Content "$files.err.txt", "$files.out.txt" | Where-Object { $_ -match 'stem |test result|panicked|p99|mean' } | ForEach-Object { Write-Line "$Label  $_" }
    Write-Line "$Label  exit=$code wall=$([math]::Round($clock.Elapsed.TotalSeconds, 1))s gpu_dedicated_peak=$([math]::Round($dedicated / 1MB))MiB gpu_shared_peak=$([math]::Round($shared / 1MB))MiB gpu_samples=$samples ram_peak=$([math]::Round($ram / 1MB))MiB"
}

Write-Line "cpu: $((Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()), load before: $((Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average)%, $(Get-Date -Format s)"
Write-Line "gpu before: $(Get-Smi)"
$env:MIV_STEM_INPUT = "$PSScriptRoot\song180.wav"
$env:MIV_STEM_ROUNDS = "$Rounds"
$env:MIV_STEM_OUT = "$Out\mix-times.txt"
foreach ($mode in 'vocals', 'four') {
    $env:MIV_STEM_MODE = $mode
    $env:MIV_STEM_MODEL = "$PSScriptRoot\models\$mode.onnx"
    Invoke-Test $mode 'stem::tests::gpu_tests::stem_1406_real_model_file_timing'
    Write-Line "gpu after ${mode}: $(Get-Smi)"
    Start-Sleep -Seconds 15
}
Invoke-Test 'mix' 'video::stem_mix::tests::stem_1406_mix_timing_four_parts_four_times_44100'
Get-Content -LiteralPath $env:MIV_STEM_OUT -ErrorAction SilentlyContinue | ForEach-Object { Write-Line "mix  $_" }
# The whole audio pump in real time without a sound device: speeds x rates x A-B x effects, off and on.
# The same mIV Sound file stands in for the user's plugin, so both plugin stages really run.
$sound = "$PSScriptRoot\mIV Sound.vst3"
$env:MIV_STEM_SECS = "$PumpSecs"
$env:MIV_STEM_OUT = "$Out\pump-load.json"
$env:MIV_STEM_VST3 = $sound
$env:MIV_STEM_SOUND = $sound
Write-Line "load before the pump: $((Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average)%, $(Get-Date -Format s)"
Invoke-Test 'pump' 'video::audio::stem_pump_tests::stem_1406_pump_load' 5400
if (Test-Path -LiteralPath $env:MIV_STEM_OUT) {
    $rows = @(Get-Content -Raw -LiteralPath $env:MIV_STEM_OUT | ConvertFrom-Json | ForEach-Object { $_ })
    Write-Line "pump  conditions=$($rows.Count)"
    foreach ($r in $rows) {
        Write-Line ("pump  speed={0} rate={1} ab={2} fx={3} on={4} | buffer_min={5:n1}ms underruns={6} ({7:n1}ms) | seeks={8} mean={9:n1} max={10:n1}ms | mix mean={11:n3} p99={12:n3} max={13:n3}ms block={14}/{15} after_seek={16}" -f $r.speed, $r.sample_rate, $r.ab_seconds, $r.effects, $r.enabled, $r.minimum_buffer_ms, $r.underrun_callbacks, $r.underrun_ms, $r.seek_count, $r.seek_mean_ms, $r.seek_max_ms, $r.mix_mean_ms, $r.mix_p99_ms, $r.mix_max_ms, $r.mix_max_block, $r.mix_blocks, $r.mix_max_post_seek)
    }
}
"finished -> $log"
