[CmdletBinding()]
param([string]$Scenario, [string]$TargetKey, [int]$ProcessId,
    [datetime]$ExpectedStartTimeUtc, [string]$SleepEvidencePath, [string]$OutputDirectory,
    [long]$RootHwnd, [long]$BackgroundHwnd, [int]$BackgroundProcessId, [string]$CaseId, [switch]$InteractiveApproved, [switch]$FromKit)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
if (-not $InteractiveApproved -or $ProcessId -le 0) { exit 2 }
. (Join-Path $PSScriptRoot 'Support.ps1')
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$scripts = Join-Path $repo 'scripts'
Import-ReleaseCheckFunctions (Join-Path $scripts 'ui-smoke.ps1') @('Get-NormalizedPath','Assert-ExactPath','Assert-NoReparsePath','Assert-NoReparseTree')
Import-ReleaseCheckFunctions (Join-Path $scripts 'build-portable.ps1') @('Get-MivOrdinalUniquePaths','Get-MivSourceFingerprintRecords','Get-MivSourceFingerprint','Assert-SmokeBuildManifest')
Import-ReleaseCheckFunctions (Join-Path $scripts 'check-idle-health.ps1') @('Get-FileLength','Format-Invariant','Test-InitialIndexScanSettled')
$exe = Join-Path $repo 'target\portable-smoke\mimageviewer.exe'
$data = Join-Path $repo 'target\portable-smoke\data'
$preflight=Invoke-ReleaseCheckPreflight {
Assert-ReleaseCheckPaths $repo $exe $data $OutputDirectory
$null = Assert-ExactPath $SleepEvidencePath (Join-Path $OutputDirectory 'completion.json') 'release-sleep-evidence'
if($FromKit){
    . (Join-Path $scripts 'relcheck-kit\KitSupport.ps1')
    $expectedFingerprint=Get-ReleaseCheckKitExpectedFingerprint $repo
    Assert-ReleaseCheckKitRunRoot $repo
    $env:PYTHONDONTWRITEBYTECODE='1'
}else{$expectedFingerprint=Get-MivSourceFingerprint $repo}
Assert-ReleaseCheckArtifact $repo -ExpectedSourceFingerprint $expectedFingerprint
Initialize-ReleaseCheckNative
$script:windowPlan=Get-Content -LiteralPath (Join-Path $OutputDirectory 'window-plan.json') -Encoding UTF8 -Raw | ConvertFrom-Json
$selected=Get-ReleaseCheckCaseGeometry $CaseId $script:windowPlan.dpi
if(($selected.window_size -join ',') -ne ($script:windowPlan.window_size -join ',')){throw 'Sampler window plan differs from the selected DPI table row.'}
}
if($preflight.exit_code -ne 0){
    [Console]::Error.WriteLine(('ReleaseChecks sampler SKIPPED: '+$preflight.environment_error))
    exit 2
}
$perf = Join-Path $data 'logs\names\perf_events.jsonl'
$app = Join-Path $data 'logs\names\mimageviewer.log'
$thresholds = Get-Content -LiteralPath (Join-Path $scripts 'idle_health_thresholds.json') -Encoding UTF8 -Raw | ConvertFrom-Json
$reportPath = Join-Path $OutputDirectory 'sampler.json'
$report = [ordered]@{ schema_version=1; case_id=$CaseId; expected_pid=$ProcessId; verdict='SKIPPED'; exit_code=2; failures=@(); failure_kinds=@(); environment_errors=@(); warnings=@(); thresholds=$thresholds }
function Get-ExactMeasuredProcess {
    param($Process)
    $p = $Process
    if ($null -eq $p) { $p = Get-Process -Id $ProcessId -ErrorAction Stop }
    # Hold this exact kernel process object through the whole measurement.
    # A reused PID cannot substitute another process while this handle is held.
    $null = $p.Handle
    $p.Refresh()
    $cim = Get-CimInstance Win32_Process -Filter "ProcessId=$ProcessId" -ErrorAction Stop
    Assert-ReleaseCheckIdentity $p $cim $ProcessId $ExpectedStartTimeUtc $exe $data
    return $p
}
try {
    $p = Get-ExactMeasuredProcess
    if (-not (Test-InitialIndexScanSettled $perf)) { throw 'Initial index scan not settled before idle pause.' }
    if($CaseId -like 'multiwindow-*'){
        $report.multiwindow=Read-ReleaseCheckMultiwindow $OutputDirectory $ProcessId $RootHwnd
    }
    $foregroundHwnd=if($CaseId -eq 'multiwindow-image-foreground'){$report.multiwindow.image.hwnd}else{$RootHwnd}
    $report.index_scan_wait='settled'; $report.identity_evidence='command_line'; $report.portable_identity_verified=$true
    if ($Scenario -eq 'video-pin-background' -and [string]::IsNullOrWhiteSpace($TargetKey)) { throw 'Video pin target key missing.' }
    Start-Sleep -Seconds ([int]$thresholds.warmup_seconds)
    $p = Get-ExactMeasuredProcess $p
    $startCpu = $p.TotalProcessorTime.TotalSeconds
    $startApp = Get-FileLength $app; $startPerf = Get-FileLength $perf
    $samples = New-Object 'Collections.Generic.List[object]'
    $sampleRoot=if($Scenario -like 'static-*'){$RootHwnd}else{0}
    $sample=Get-ReleaseCheckWindowSample $ProcessId -RootHwnd $sampleRoot
    if($CaseId -like 'multiwindow-*'){
        $sample | Add-Member -MemberType NoteProperty -Name multiwindow -Value (Get-ReleaseCheckMultiwindowSample $ProcessId $report.multiwindow)
    }
    $samples.Add($sample)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $startUtc = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    while ($clock.Elapsed.TotalSeconds -lt [double]$thresholds.measure_seconds) {
        # WMI takes ~1 second on some machines. Keep it outside the measured
        # window; poll the held handle and native HWNDs at a bounded cadence.
        $remainingMs = ([double]$thresholds.measure_seconds - $clock.Elapsed.TotalSeconds) * 1000
        if ($remainingMs -gt 0) { Start-Sleep -Milliseconds ([int][Math]::Min(250, [Math]::Ceiling($remainingMs))) }
        $p.Refresh()
        if ($p.HasExited) { throw 'Owned measured process exited during measurement.' }
        $sample=Get-ReleaseCheckWindowSample $ProcessId -RootHwnd $sampleRoot
        if($CaseId -like 'multiwindow-*'){
            $sample | Add-Member -MemberType NoteProperty -Name multiwindow -Value (Get-ReleaseCheckMultiwindowSample $ProcessId $report.multiwindow)
        }
        $samples.Add($sample)
        if ('System.Windows.Forms.Application' -as [type]) { [Windows.Forms.Application]::DoEvents() }
    }
    $endUtc = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds(); $clock.Stop()
    $p.Refresh()
    if ($p.HasExited) { throw 'Owned measured process exited at measurement end.' }
    $endCpu = $p.TotalProcessorTime.TotalSeconds
    $endApp = Get-FileLength $app; $endPerf = Get-FileLength $perf
    $report.measure_start_unix_ms=$startUtc; $report.measure_end_unix_ms=$endUtc
    $report.wall_seconds=$clock.Elapsed.TotalSeconds; $report.window_samples=@($samples.ToArray())
    $report.metrics=[ordered]@{cpu_delta_secs=$endCpu-$startCpu; cpu_one_core_ratio=($endCpu-$startCpu)/$clock.Elapsed.TotalSeconds; app_log_growth_bytes=$endApp-$startApp; perf_log_growth_bytes=$endPerf-$startPerf}
    $report.cpu_core_ratio=$report.metrics.cpu_one_core_ratio
    $report.app_log_growth_bytes=$report.metrics.app_log_growth_bytes; $report.perf_log_growth_bytes=$report.metrics.perf_log_growth_bytes
    # These completed external measurements are independent of perf clock and
    # delivery evidence. Preserve observed failures even if those proofs fail.
    if ($report.metrics.cpu_one_core_ratio -gt $thresholds.max_cpu_core_ratio) { $report.failures += 'CPU one-core limit exceeded.'; $report.failure_kinds += 'performance' }
    elseif ($report.metrics.cpu_one_core_ratio -gt $thresholds.target_cpu_core_ratio) { $report.warnings += 'CPU target exceeded.' }
    if ($report.metrics.app_log_growth_bytes -gt $thresholds.max_app_log_growth_bytes -or $report.metrics.perf_log_growth_bytes -gt $thresholds.max_perf_log_growth_bytes) { $report.failures += 'Log growth limit exceeded.'; $report.failure_kinds += 'performance' }
    if ($report.metrics.app_log_growth_bytes -lt 0 -or $report.metrics.perf_log_growth_bytes -lt 0) { throw 'Logs rotated during measurement.' }
    $report.process_alive_start=$true; $report.process_alive_end=$true
    $report.root_hwnd=$RootHwnd; $report.background_hwnd=$BackgroundHwnd; $report.background_process_id=$BackgroundProcessId
    # Revalidate exe/data/command line against the same held process, after
    # capturing all external metrics (including already observed failures).
    $null = Get-ExactMeasuredProcess $p
    # Window validity is independent of clock containment. Preserve a failed
    # lifetime verdict and still collect the real worker completion boundaries.
    try { Assert-ReleaseCheckWindowSamples $samples $Scenario $ProcessId $foregroundHwnd $BackgroundHwnd $BackgroundProcessId }
    catch { $report.environment_errors += $_.Exception.Message }
    # Reuse the existing samples: prove that covering the static root did not
    # resize it, that its DPI still matches fixture generation, and that its
    # physical outer rectangle stays inside the current primary work area.
    if($Scenario -like 'static-*'){
        foreach($sample in $samples){
            try { Assert-ReleaseCheckWindowGeometry $sample.window_geometry $script:windowPlan }
            catch { $report.environment_errors += $_.Exception.Message;break }
        }
    }
    # The real worker boundary, not notification arrival, closes the clock window.
    $wait = [Diagnostics.Stopwatch]::StartNew()
    while (-not (Test-Path -LiteralPath $SleepEvidencePath -PathType Leaf)) {
        if ($wait.Elapsed.TotalSeconds -gt 45) { throw 'Worker sleep completion evidence missing.' }
        Start-Sleep -Milliseconds 100
    }
    $sleep = Get-Content -LiteralPath $SleepEvidencePath -Encoding UTF8 -Raw | ConvertFrom-Json
    if ($sleep.pid -ne $ProcessId) { throw 'Worker sleep PID mismatch.' }
    $report.sleep_start_unix_ms=$sleep.sleep_start_unix_ms; $report.sleep_end_unix_ms=$sleep.sleep_end_unix_ms
    Write-ReleaseCheckJson $reportPath $report
    $clockReport = Join-Path $OutputDirectory 'clock.json'
    & python (Join-Path $scripts 'release_check_analysis.py') clock-window $perf --sampler $reportPath --expected-pid $ProcessId --json-out $clockReport
    if ($LASTEXITCODE -ne 0) { throw 'Session clock/sleep containment could not be verified.' }
    $converted = Get-Content -LiteralPath $clockReport -Encoding UTF8 -Raw | ConvertFrom-Json
    $report.evidence=[ordered]@{clock=$converted.evidence.clock; process=[ordered]@{pid=$ProcessId; start_time_utc=$ExpectedStartTimeUtc.ToString('o'); path=$exe; data_dir=$data; identity_evidence='command_line'}}
    # Master requires a stored shutdown delivery checkpoint. The worker is
    # still asleep here: evaluate perf only in Run.ps1 after normal process exit.
    # This sampler verdict covers external CPU/log/window metrics only.
    $report.perf_evaluation='deferred_until_normal_exit'
} catch { $report.environment_errors += $_.Exception.Message }
$report.verdict=if($report.failures.Count){'FAIL'}elseif($report.environment_errors.Count){'SKIPPED'}elseif($report.warnings.Count){'PASS_WITH_WARNINGS'}else{'PASS'}
$report.exit_code=if($report.failures.Count){1}elseif($report.environment_errors.Count){2}else{0}
Write-ReleaseCheckJson $reportPath $report
exit $report.exit_code
