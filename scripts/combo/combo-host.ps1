# Sub PC host entry point. Does not send input or elevate itself.
[CmdletBinding()]
param(
    [string]$Root = 'C:\miv-combo', [string]$WindowStart = '01:00', [string]$WindowEnd = '07:00',
    [ValidateRange(1, 1440)][int]$BatchMinutes = 30,
    [ValidateRange(1, 86400)][int]$CaseTimeoutSeconds = 180, [switch]$RunNow
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Nightly.ps1')
$started = Get-Date
$stamp = $started.ToString('yyyyMMdd-HHmmss-fff') + '-Disable-' + [Guid]::NewGuid().ToString('N').Substring(0, 8)
$Root = [IO.Path]::GetFullPath($Root)
$result = Join-Path $Root "results\$stamp"
$work = Join-Path $Root "work\$stamp"
$state = 'host-error'; $reasons = @(); $cleanup = @(); $guestCrash = $false
$kit = $null; $launched = $false; $exitCode = 1; $lock = $null; $out = $null; $resultReady = $false
$sandboxControl = $null
try {
    Assert-ComboNoReparsePath $Root
    foreach ($path in @($result, $work, (Join-Path $Root 'host.lock'))) { Assert-ComboNoReparsePath $path }
    $null = New-Item -ItemType Directory -Path $result -Force
    $resultReady = $true
    # A file lock also excludes a manual invocation racing the scheduled task.
    $lock = [IO.File]::Open((Join-Path $Root 'host.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    $window = Get-ComboWindow -Now $started -Start $WindowStart -End $WindowEnd -BatchMinutes $BatchMinutes -RunNow:$RunNow
    if (-not $window.Allowed) { $state = $window.Reason; $reasons += 'No Sandbox started: night window must fit a full batch plus five minutes for cleanup.' }
    elseif (@(Get-ComboSandboxVm).Count) { $state = 'sandbox-busy'; $reasons += 'Existing vmmemWindowsSandbox; no Sandbox started or stopped.' }
    else {
        $drop = Join-Path $Root 'drop'
        $null = @(Get-ComboTreeFiles $drop)
        # Directory timestamp is deliberately used before trusting any metadata.
        # A corrupt newest kit fails this batch; never fall back to an older kit.
        $candidates = @(Get-ChildItem -LiteralPath $drop -Directory | Where-Object {
            Test-Path -LiteralPath (Join-Path $_.FullName 'kit.json') -PathType Leaf
        } | Sort-Object LastWriteTimeUtc, Name -Descending)
        if (-not $candidates.Count) { $state = 'bad-kit'; throw 'No kit directory in drop.' }
        $source = $candidates[0].FullName
        $state = 'bad-kit'
        $kit = Assert-ComboKit $source
        $inputDir = Join-Path $work 'in'
        $out = Join-Path $work 'out'
        Copy-ComboTree $source $inputDir
        $kit = Assert-ComboKit $inputDir
        Copy-Item -LiteralPath (Join-Path $inputDir 'kit.json') -Destination (Join-Path $result 'kit.json')
        $deadline = $window.BatchDeadline
        $guestDeadline = $deadline.AddSeconds(-60)
        Write-ComboJson (Join-Path $result 'host-config.json') ([ordered]@{
            source = $source; snapshot = $inputDir; run_now = [bool]$RunNow; window_start = $WindowStart
            window_end = $WindowEnd; batch_minutes = $BatchMinutes; case_timeout_seconds = $CaseTimeoutSeconds
            batch_deadline_utc = $deadline.ToUniversalTime().ToString('o'); guest_deadline_utc = $guestDeadline.ToUniversalTime().ToString('o'); cleanup_budget_minutes = 5
        })
        $null = New-Item -ItemType Directory -Path $out
        if ((Get-Date) -ge $guestDeadline) { $state = 'batch-timeout'; throw 'Guest deadline expired during staging; no Sandbox started.' }
        if (@(Get-ComboSandboxVm).Count) { $state = 'sandbox-busy'; throw 'Sandbox became busy during staging; no Sandbox started or stopped.' }
        $sandboxControl = New-ComboSandboxControl
        Write-ComboJson (Join-Path $result 'sandbox-control.json') $sandboxControl
        $wsb = Join-Path $work 'nightly.wsb'
        [IO.File]::WriteAllText($wsb, (New-ComboWsb -InputDir $inputDir -OutputDir $out -GuestDeadlineUtc ([DateTimeOffset]$guestDeadline) -CaseTimeoutSeconds $CaseTimeoutSeconds), (New-Object Text.UTF8Encoding($false)))
        $state = 'host-error'
        $null = Start-Process -FilePath $wsb -PassThru
        $launched = $true
        $vmStarted = Get-Date; $seenVm = $false
        $done = Join-Path $out 'done.txt'
        while ($true) {
            $vmPresent = @(Get-ComboSandboxVm).Count -gt 0
            if ($vmPresent) { $seenVm = $true }
            if ($sandboxControl.status -eq 'awaiting-guest' -and (Test-Path -LiteralPath (Join-Path $out 'logon.txt') -PathType Leaf)) {
                Set-ComboSandboxId -Control $sandboxControl -GuestMarker (Join-Path $out 'logon.txt')
                Write-ComboJson (Join-Path $result 'sandbox-control.json') $sandboxControl
            }
            # A guest deadline shutdown is a timeout even if the VM disappears
            # before the host deadline or the host observes it only afterwards.
            if (-not $vmPresent -and -not (Test-Path -LiteralPath $done -PathType Leaf)) {
                $gone = Get-ComboVmGoneVerdict -HeartbeatPath (Join-Path $out 'heartbeat.txt')
                if ($seenVm -or $gone.State -eq 'batch-timeout' -or ((Get-Date) - $vmStarted).TotalSeconds -ge 120) {
                    $state = $gone.State; $reasons += $gone.Reason; break
                }
            }
            # The wall-clock limit wins even if done.txt appears after it.
            if ((Get-Date) -ge $deadline) { $state = 'batch-timeout'; $reasons += 'Batch deadline reached.'; break }
            if (Test-Path -LiteralPath $done -PathType Leaf) {
                $state = 'runner-error'
                $guest = Get-Content -LiteralPath (Join-Path $out 'summary.json') -Encoding UTF8 -Raw | ConvertFrom-Json
                $doneState = (Get-Content -LiteralPath $done -Raw -Encoding UTF8).Trim()
                if ($guest.schema -ne 1 -or $guest.batch_state -cne $doneState) { throw 'Invalid or inconsistent guest completion evidence.' }
                if ($doneState -cin @('completed', 'aborted') -and @($guest.trials).Count -gt 0) {
                    foreach ($trial in $guest.trials) {
                        if ($trial.verdict -cnotin @('Success', 'Failure', 'Crash', 'ShutdownHang', 'Environment') -or -not @($trial.reasons).Count) {
                            throw 'Missing guest trial verdict/reason.'
                        }
                    }
                    $state = $doneState; $exitCode = 0
                } else { $state = 'runner-error'; $reasons += "Runner did not finish with judged trials: $doneState" }
                break
            }
            Start-Sleep -Seconds 2
        }
    }
} catch {
    $reasons += $_.Exception.Message
    Write-Host "Nightly: $state; $($_.Exception.Message)"
} finally {
    if ($launched) {
        # done.txt is written after all guest output. Allow its requested shutdown,
        # then close any remaining Sandbox clients, including error dialogs.
        if ($state -eq 'batch-timeout') {
            # One grace interval after the deadline for the independent guest
            # heartbeat shutdown. No retry or second grace period after wsb stop.
            $shutdownLimit = $deadline.AddSeconds(90)
            while ((Get-Date) -lt $shutdownLimit -and @(Get-ComboSandboxVm).Count) { Start-Sleep -Seconds 2 }
            $reasons += 'Guest self-shutdown grace ended (at most 90 seconds after batch deadline).'
        } elseif ($state -cin @('completed', 'aborted', 'runner-error')) {
            $shutdownLimit = (Get-Date).AddSeconds(10)
            if ($deadline -lt $shutdownLimit) { $shutdownLimit = $deadline }
            while (@(Get-ComboSandboxVm).Count -and (Get-Date) -lt $shutdownLimit) { Start-Sleep -Seconds 1 }
        }
        # The guest may have written its marker or stopped during the grace.
        if ($sandboxControl.status -eq 'awaiting-guest' -and (Test-Path -LiteralPath (Join-Path $out 'logon.txt') -PathType Leaf)) {
            Set-ComboSandboxId -Control $sandboxControl -GuestMarker (Join-Path $out 'logon.txt')
            Write-ComboJson (Join-Path $result 'sandbox-control.json') $sandboxControl
        }
        if (-not @(Get-ComboSandboxVm).Count -and -not (Test-Path -LiteralPath $done -PathType Leaf)) {
            $gone = Get-ComboVmGoneVerdict -HeartbeatPath (Join-Path $out 'heartbeat.txt')
            $state = $gone.State
            if ($reasons -notcontains $gone.Reason) { $reasons += $gone.Reason }
        }
        try { $cleanup = @(Stop-ComboSandbox -Control $sandboxControl) }
        catch { $reasons += "Sandbox cleanup failed: $($_.Exception.Message)"; $exitCode = 1 }
        if (@(Get-ComboSandboxVm).Count) {
            $reasons += 'Sandbox VM still present after cleanup request; no retry.'; $exitCode = 1
        }
    }
    if ($resultReady) {
        try {
            if ($out -and (Test-Path -LiteralPath $out)) {
                # Keep the raw guest summary even when host state supersedes it.
                Copy-ComboTree $out (Join-Path $result 'guest')
                if (Test-Path -LiteralPath (Join-Path $out 'summary.json')) {
                    Copy-Item -LiteralPath (Join-Path $out 'summary.json') -Destination (Join-Path $result 'summary.json')
                }
            }
        } catch { $reasons += "Result copy failed: $($_.Exception.Message); work retained at $work"; $exitCode = 1 }
        $ended = Get-Date
        try { $guestCrash = Export-ComboHostEvents -Path (Join-Path $result 'host-events.txt') -Started $started -Ended $ended }
        catch { $reasons += "Host event collection failed: $($_.Exception.Message)"; $exitCode = 1 }
        try {
            $null = Write-ComboReport -ResultDir $result -State $state -StartedUtc $started.ToUniversalTime().ToString('o') -EndedUtc $ended.ToUniversalTime().ToString('o') -Kit $kit -Reasons $reasons -Cleanup $cleanup -GuestKernelCrash $guestCrash
            Set-Content -LiteralPath (Join-Path $Root 'results\latest.txt') -Value $stamp -Encoding ASCII
            Write-Host "Report: $result\report.txt; batch=$state; exit=$exitCode"
        } catch { Write-Host "Result collection/report failed: $($_.Exception.Message); work retained at $work"; $exitCode = 1 }
    } else { Write-Host 'Result path was not safely prepared; no report files written.' }
    if ($null -ne $lock) { $lock.Dispose() }
}
exit $exitCode
