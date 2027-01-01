# Section 1.926 stage 1 item 7: UI responsiveness A/B runner for sub-PC2.
#
# Runs the test-script core builds A (stage 0) and B (stage 1) with the same
# scripted scenario: open a fixture folder in a fresh data dir (thumbnails are
# generated), open the first image in fullscreen with AI upscale enabled, wait,
# turn pages while upscales are in flight, then wait for the last one. The perf
# log of every run is kept for analysis on the main PC.
#
# No SendInput. Keys are injected inside the app by --test-script. The runner
# only brings the test window of its own process to the foreground (the app's
# focus gate needs it), like scripts\page-turn-smoke.ps1.
#
# ASCII only (Windows PowerShell 5.1).
[CmdletBinding()]
param(
    # Empty means the folder of this script ($PSScriptRoot is empty in a param default under powershell -File).
    [string]$KitPath,
    [string]$ResultsPath,
    # The bench kit already on the machine holds models, the TensorRT pack and engines.
    [string]$TemplatePath,
    # Repository or benchmark kit containing scripts/hq-model-test-assets.ps1 and its tools.
    [string]$HqAssetsRoot,
    [ValidateRange(1, 10)][int]$Rounds = 2,
    [string[]]$Backends = @('tensorrt', 'directml'),
    [ValidateRange(0, 5)][int]$WarmupRuns = 1,
    [switch]$Smoke,
    # Builds compared in each round, in this order (folders under artifacts\).
    # powershell -File passes 'B,C' as one string, so lists are split on commas below.
    [string[]]$Labels = @('A', 'B'),
    [ValidateRange(30, 900)][int]$RunTimeoutSeconds = 150,
    [ValidateRange(50, 5000)][int]$ThumbImages = 320,
    # Must equal the CARGO_MANIFEST_DIR the cores were built from (evidence dir contract).
    [string]$EvidenceRepo = 'C:\home\mimageviewer\.claude\worktrees\dazzling-gagarin-9b0ee2',
    [Parameter(Mandatory = $true)][string]$Observer,
    [Parameter(Mandatory = $true)][string]$EnvironmentNote
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$utf8 = New-Object Text.UTF8Encoding($false)

if (-not $KitPath) { $KitPath = Split-Path -Parent $MyInvocation.MyCommand.Path }
function Split-List {
    param([string[]]$Values, [string[]]$Allowed, [string]$Name)
    $out = @($Values | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    foreach ($v in $out) { if ($Allowed -notcontains $v) { throw "Invalid -$Name value: $v (allowed: $($Allowed -join ', '))" } }
    if ($out.Count -eq 0) { throw "-$Name is empty" }
    return , $out
}
$Labels = Split-List $Labels @('A', 'B', 'C', 'D') 'Labels'
$Backends = Split-List $Backends @('tensorrt', 'directml') 'Backends'
$KitPath = [IO.Path]::GetFullPath($KitPath)
if (-not $ResultsPath) {
    $stamp = [DateTime]::Now.ToString('yyyyMMdd-HHmmss')
    $ResultsPath = Join-Path (Split-Path -Parent $KitPath) ("ui926-results-" + $stamp)
}
$ResultsPath = [IO.Path]::GetFullPath($ResultsPath)
if (-not $TemplatePath) { $TemplatePath = Join-Path (Split-Path -Parent $KitPath) 'kit-926-s1\template-data' }
$template = [IO.Path]::GetFullPath($TemplatePath)
if (-not $HqAssetsRoot) {
    $HqAssetsRoot = if (Test-Path -LiteralPath (Join-Path $KitPath 'scripts\hq-model-test-assets.ps1')) {
        $KitPath
    } else { Split-Path -Parent $PSScriptRoot }
}
. (Join-Path $HqAssetsRoot 'scripts\hq-model-test-assets.ps1')
# Validate all writable roots before fixture creation, result writes, or any startup.
# EvidenceRepo is a build-time path contract; it need not contain source files.
$ResultsPath = Assert-MivTestOutputPath -Path $ResultsPath -BasePath $KitPath -Recurse
$KitPath = Assert-MivTestOutputPath -Path $KitPath -BasePath $KitPath -Recurse
$script:UiAbEvidenceRoot = Assert-MivTestOutputPath -Path (Join-Path $EvidenceRepo 'target\ui-smoke-runs') -BasePath $KitPath -Recurse
Assert-HqTestModels (Join-Path $template 'models')
if ([IO.Path]::GetPathRoot($template) -ine [IO.Path]::GetPathRoot($ResultsPath)) { throw 'TemplatePath and ResultsPath must be on the same volume (hard links).' }
# fixture2: 6000x4500 PNGs so the visible grid cells keep the thumbnail workers busy
# while the first upscales run (fixture v1 finished its 47 visible cells in a few seconds).
$fixture = Join-Path $KitPath 'fixture2'
$scriptPath = Join-Path $KitPath 'upscale-926-responsiveness.rhai'
$exeByLabel = @{}
foreach ($label in $Labels) { $exeByLabel[$label] = Join-Path $KitPath ('artifacts\' + $label + '\mimageviewer-core.exe') }
$models = @{ tensorrt = 'realcugan_4x'; directml = 'realesr_general_v3' }

foreach ($path in (@($template, $scriptPath) + @($exeByLabel.Values))) {
    if (-not (Test-Path -LiteralPath $path)) { throw "Missing kit item: $path" }
}
foreach ($dir in @('models', 'tensorrt')) {
    if (-not (Test-Path -LiteralPath (Join-Path $template $dir))) { throw "Missing template-data\$dir" }
}

function Assert-NoReparse {
    param([string]$Path)
    $cursor = [IO.Path]::GetFullPath($Path)
    while ($cursor) {
        if (Test-Path -LiteralPath $cursor) {
            if ((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Reparse point refused: $cursor"
            }
        }
        $parent = Split-Path -Parent $cursor
        if (-not $parent -or $parent -eq $cursor) { break }
        $cursor = $parent
    }
}

function Write-Json {
    param([string]$Path, $Value)
    [IO.File]::WriteAllText($Path, (ConvertTo-Json -InputObject $Value -Depth 12), $utf8)
}

function Quote-NativeArgument {
    param([string]$Value)
    return '"' + [regex]::Replace([regex]::Replace($Value, '(\\*)"', '$1$1\"'), '(\\+)$', '$1$1') + '"'
}

# ---- fixture ---------------------------------------------------------------
function New-Fixture {
    param([string]$Root, [int]$ThumbCount)
    Add-Type -AssemblyName System.Drawing
    New-Item -ItemType Directory -Path $Root -Force | Out-Null
    $rng = New-Object System.Random(926)
    $jpegCodec = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() |
        Where-Object { $_.MimeType -eq 'image/jpeg' }
    $encParams = New-Object System.Drawing.Imaging.EncoderParameters(1)
    $encParams.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter(
        [System.Drawing.Imaging.Encoder]::Quality, [long]90)
    $jobs = @()
    for ($i = 0; $i -lt 10; $i++) { $jobs += , @(('a{0:D2}.jpg' -f $i), 1920, 1440, 'jpg', 400) }
    for ($i = 0; $i -lt $ThumbCount; $i++) { $jobs += , @(('b{0:D4}.png' -f $i), 6000, 4500, 'png', 160) }
    $n = 0
    foreach ($job in $jobs) {
        $name = $job[0]; $w = $job[1]; $h = $job[2]; $kind = $job[3]; $shapes = $job[4]
        $bmp = New-Object System.Drawing.Bitmap($w, $h)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.Clear([System.Drawing.Color]::FromArgb(255, $rng.Next(256), $rng.Next(256), $rng.Next(256)))
        for ($s = 0; $s -lt $shapes; $s++) {
            $color = [System.Drawing.Color]::FromArgb(160 + $rng.Next(96), $rng.Next(256), $rng.Next(256), $rng.Next(256))
            $brush = New-Object System.Drawing.SolidBrush($color)
            $x = $rng.Next($w); $y = $rng.Next($h); $rw = 8 + $rng.Next([int]($w / 6)); $rh = 8 + $rng.Next([int]($h / 6))
            if ($s % 2 -eq 0) { $g.FillEllipse($brush, $x, $y, $rw, $rh) } else { $g.FillRectangle($brush, $x, $y, $rw, $rh) }
            $brush.Dispose()
        }
        $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::Black, 2)
        for ($s = 0; $s -lt 60; $s++) {
            $g.DrawLine($pen, $rng.Next($w), $rng.Next($h), $rng.Next($w), $rng.Next($h))
        }
        $pen.Dispose()
        $g.Dispose()
        $path = Join-Path $Root $name
        if ($kind -eq 'jpg') { $bmp.Save($path, $jpegCodec, $encParams) }
        else { $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png) }
        $bmp.Dispose()
        $n++
        if ($n % 100 -eq 0) { Write-Host ("  fixture {0}/{1}" -f $n, $jobs.Count) }
    }
    Write-Json (Join-Path $Root 'fixture.json') ([ordered]@{
        seed = 926; upscale_targets = 10; upscale_size = '1920x1440 jpg'
        thumb_images = $ThumbCount; thumb_size = '6000x4500 png'; created_utc = [DateTime]::UtcNow.ToString('o')
    })
}

if (-not (Test-Path -LiteralPath (Join-Path $fixture 'fixture.json'))) {
    Write-Host "[ui926] generating fixture in $fixture (one time)"
    if (Test-Path -LiteralPath $fixture) { Remove-Item -LiteralPath $fixture -Recurse -Force }
    New-Fixture -Root $fixture -ThumbCount $ThumbImages
}

# ---- run data ----------------------------------------------------------------
function Copy-RealTree {
    param([string]$Source, [string]$Destination)
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    foreach ($item in (Get-ChildItem -LiteralPath $Source -Force)) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point refused: $($item.FullName)" }
        $dest = Join-Path $Destination $item.Name
        if ($item.PSIsContainer) { Copy-RealTree $item.FullName $dest }
        else { Copy-Item -LiteralPath $item.FullName -Destination $dest }
    }
}
function Link-Tree {
    param([string]$Source, [string]$Destination, [Collections.ArrayList]$Linked)
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    foreach ($item in (Get-ChildItem -LiteralPath $Source -Force)) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point refused: $($item.FullName)" }
        $dest = Join-Path $Destination $item.Name
        if ($item.PSIsContainer) { Link-Tree $item.FullName $dest $Linked }
        else {
            New-Item -ItemType HardLink -Path $dest -Target $item.FullName | Out-Null
            [void]$Linked.Add([ordered]@{ source = $item.FullName; bytes = $item.Length; mtime_utc = $item.LastWriteTimeUtc.ToString('o') })
        }
    }
}
function Initialize-RunData {
    param([string]$Destination)
    New-Item -ItemType Directory -Path $Destination | Out-Null
    $linked = New-Object Collections.ArrayList
    foreach ($item in (Get-ChildItem -LiteralPath $template -Force)) {
        $dest = Join-Path $Destination $item.Name
        # Only the read-only TensorRT pack is shared (hard links on the same volume).
        if ($item.PSIsContainer -and $item.Name -eq 'tensorrt') { Link-Tree $item.FullName $dest $linked }
        elseif ($item.PSIsContainer) { Copy-RealTree $item.FullName $dest }
        else { Copy-Item -LiteralPath $item.FullName -Destination $dest }
    }
    return , $linked
}
function Test-Linked {
    param([Collections.ArrayList]$Linked)
    $bad = @()
    foreach ($r in $Linked) {
        $f = Get-Item -LiteralPath $r.source -Force
        if ($f.Length -ne $r.bytes -or $f.LastWriteTimeUtc.ToString('o') -ne $r.mtime_utc) { $bad += $r.source }
    }
    return , $bad
}

# ---- focus (same approach as scripts\page-turn-smoke.ps1) ----------------------
if (-not ('MivUi926Window' -as [type])) {
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class MivUi926Window
{
    delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool attach);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] static extern IntPtr SetFocus(IntPtr hWnd);
    static bool Focus(IntPtr hWnd)
    {
        IntPtr foreground = GetForegroundWindow();
        uint ignored;
        if (foreground == hWnd) { return true; }
        uint foregroundThread = GetWindowThreadProcessId(foreground, out ignored);
        uint targetThread = GetWindowThreadProcessId(hWnd, out ignored);
        uint currentThread = GetCurrentThreadId();
        bool a = foregroundThread != 0 && foregroundThread != currentThread && AttachThreadInput(currentThread, foregroundThread, true);
        bool b = targetThread != 0 && targetThread != currentThread && AttachThreadInput(currentThread, targetThread, true);
        BringWindowToTop(hWnd);
        bool focused = SetForegroundWindow(hWnd);
        SetFocus(hWnd);
        if (b) { AttachThreadInput(currentThread, targetThread, false); }
        if (a) { AttachThreadInput(currentThread, foregroundThread, false); }
        return focused;
    }
    public static bool FocusLargestVisibleWindow(uint processId)
    {
        IntPtr candidate = IntPtr.Zero;
        long candidateArea = -1;
        EnumWindows(delegate(IntPtr hWnd, IntPtr ignored) {
            uint owner;
            GetWindowThreadProcessId(hWnd, out owner);
            if (owner != processId || !IsWindowVisible(hWnd)) { return true; }
            RECT rect;
            if (!GetWindowRect(hWnd, out rect)) { return true; }
            long area = Math.Max(0, rect.Right - rect.Left) * (long)Math.Max(0, rect.Bottom - rect.Top);
            if (area > candidateArea) { candidate = hWnd; candidateArea = area; }
            return true;
        }, IntPtr.Zero);
        return candidate != IntPtr.Zero && Focus(candidate);
    }
}
'@
}

function Stop-KitProcesses {
    $kitPrefix = $KitPath.TrimEnd('\') + '\'
    $left = @(Get-CimInstance Win32_Process -Filter "Name='mimageviewer-core.exe'" |
        Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($kitPrefix, [StringComparison]::OrdinalIgnoreCase) })
    foreach ($p in $left) {
        Write-Host ("  stopping leftover kit process {0} {1}" -f $p.ProcessId, $p.ExecutablePath)
        Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
    }
    return $left.Count
}

function Get-EnvironmentRecord {
    $gpu = @(); $cpu = @(); $plan = $null; $ac = $null
    try { $gpu = @(Get-CimInstance Win32_VideoController | Select-Object Name, DriverVersion) } catch {}
    try { $cpu = @(Get-CimInstance Win32_Processor | Select-Object Name, NumberOfCores, NumberOfLogicalProcessors) } catch {}
    try { $plan = (@(& powercfg.exe /getactivescheme 2>&1) -join ' ') } catch {}
    try {
        $b = @(Get-CimInstance Win32_Battery)
        if ($b.Count -gt 0) { $ac = $b[0].BatteryStatus }
    } catch {}
    return [ordered]@{
        captured_utc = [DateTime]::UtcNow.ToString('o'); machine = $env:COMPUTERNAME; observer = $Observer
        note = $EnvironmentNote; gpu = $gpu; cpu = $cpu; logical_processors = [Environment]::ProcessorCount
        battery_status = $ac; active_power_plan = $plan; session_name = $env:SESSIONNAME
    }
}

# ---- one run -----------------------------------------------------------------
function Invoke-UiRun {
    param([string]$Name, [string]$Label, [string]$Backend)
    $runPath = Join-Path $ResultsPath $Name
    New-Item -ItemType Directory -Path $runPath | Out-Null
    $data = Join-Path $runPath 'data'
    $linked = Initialize-RunData $data
    $overlay = [ordered]@{
        first_setup_completed = $true
        ai_feature_mode = 'high_quality'
        ai_upscale_enabled = $true
        ai_backend = $Backend
        ai_upscale_model_override = $models[$Backend]
        # Fullscreen AI upscale is driven by the adjustment preset, not ai_upscale_enabled.
        global_preset = [ordered]@{ upscale_model = $models[$Backend] }
        # Small cells: about 200 visible thumbnails in an 1800x1000 window.
        grid_cols = 20
    }
    $overlayPath = Join-Path $runPath 'settings-override.json'
    [IO.File]::WriteAllText($overlayPath, (ConvertTo-Json -InputObject $overlay), $utf8)

    $runsRoot = $script:UiAbEvidenceRoot
    New-Item -ItemType Directory -Path $runsRoot -Force | Out-Null
    Assert-NoReparse $runsRoot
    $evidence = Join-Path $runsRoot ('ui926-' + $Name + '-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory -Path $evidence | Out-Null

    $exe = $exeByLabel[$Label]
    $argList = @('--data-dir', $data, '--perf-log', '--test-script', $scriptPath,
        '--test-evidence-dir', $evidence, '--settings-override', $overlayPath, '--window-size', '1800x1000', $fixture)
    $argLine = ($argList | ForEach-Object { Quote-NativeArgument $_ }) -join ' '
    $leftBefore = Stop-KitProcesses
    Write-Host ("[ui926] {0}: {1} {2} {3}" -f $Name, $Label, $Backend, $models[$Backend])
    $started = [DateTime]::UtcNow
    $proc = Start-Process -FilePath $exe -ArgumentList $argLine -PassThru
    $deadline = (Get-Date).AddSeconds($RunTimeoutSeconds)
    while (-not $proc.HasExited -and (Get-Date) -lt $deadline) {
        $null = [MivUi926Window]::FocusLargestVisibleWindow([uint32]$proc.Id)
        Start-Sleep -Milliseconds 100
        $proc.Refresh()
    }
    $timedOut = $false
    if (-not $proc.HasExited) {
        $timedOut = $true
        Write-Host "  timed out; killing"
        $proc.Kill(); $proc.WaitForExit()
    }
    $exit = $proc.ExitCode
    Start-Sleep -Milliseconds 1500
    $leftAfter = Stop-KitProcesses
    $finished = [DateTime]::UtcNow

    $logs = Join-Path $data 'logs'
    if (Test-Path -LiteralPath $logs) { Copy-RealTree $logs (Join-Path $runPath 'logs') }
    $shots = Join-Path $evidence 'screenshots'
    if (Test-Path -LiteralPath $shots) { Copy-RealTree $shots (Join-Path $runPath 'screenshots') }
    $changed = Test-Linked $linked
    $perf = Join-Path $runPath 'logs\v2\perf_events.jsonl'
    Write-Json (Join-Path $runPath 'run.json') ([ordered]@{
        name = $Name; label = $Label; backend = $Backend; model = $models[$Backend]
        exe = $exe; exe_sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
        args = $argList; started_utc = $started.ToString('o'); finished_utc = $finished.ToString('o')
        exit_code = $exit; timed_out = $timedOut; perf_log_present = (Test-Path -LiteralPath $perf)
        leftover_before = $leftBefore; leftover_after = $leftAfter
        linked_pack_files = $linked.Count; linked_pack_changed = $changed
    })
    # Drop the heavy copies (models, pack links, caches); logs are kept above.
    Remove-Item -LiteralPath $data -Recurse -Force
    Remove-Item -LiteralPath $evidence -Recurse -Force
    $aiBegin = 0; $aiCancel = 0; $thumbs = 0
    if (Test-Path -LiteralPath $perf) {
        foreach ($line in [IO.File]::ReadLines($perf)) {
            if ($line.Contains('"upscale_begin"')) { $aiBegin++ }
            elseif ($line.Contains('"upscale_cancel"')) { $aiCancel++ }
            elseif ($line.Contains('"decode_end"') -and $line.Contains('"thumb"')) { $thumbs++ }
        }
    }
    Write-Host ("  exit={0} timed_out={1} perf_log={2} pack_changed={3} upscale_begin={4} upscale_cancel={5} thumb_decode_end={6}" -f $exit, $timedOut, (Test-Path -LiteralPath $perf), $changed.Count, $aiBegin, $aiCancel, $thumbs)
    if ($exit -eq 0 -and $aiBegin -eq 0) {
        Write-Host '  NO AI UPSCALE RAN: the measurement precondition failed; stop and report.'
        return 99
    }
    return $exit
}

# ---- plan ----------------------------------------------------------------------
New-Item -ItemType Directory -Path $ResultsPath -Force | Out-Null
Write-Json (Join-Path $ResultsPath 'environment.json') (Get-EnvironmentRecord)
$plan = @()
if ($Smoke) {
    $plan += , @('smoke', $Labels[-1], 'directml')
} else {
    for ($w = 1; $w -le $WarmupRuns; $w++) { $plan += , @(('warm{0}' -f $w), $Labels[-1], $Backends[0]) }
    for ($r = 1; $r -le $Rounds; $r++) {
        foreach ($backend in $Backends) {
            foreach ($label in $Labels) { $plan += , @(('r{0}' -f $r), $label, $backend) }
        }
    }
}
$i = 0
$failures = 0
foreach ($step in $plan) {
    $i++
    $name = '{0:D2}-{1}-{2}-{3}' -f $i, $step[0], $step[2], $step[1]
    $code = Invoke-UiRun -Name $name -Label $step[1] -Backend $step[2]
    if ($code -ne 0) { $failures++ }
    if ($code -eq 99) { Write-Host '[ui926] stopping: no AI upscale ran'; break }
}
Write-Host "[ui926] results: $ResultsPath  runs=$($plan.Count) nonzero_exit=$failures"
Write-Host "Return the whole results folder (logs only, no models) to the main PC."
