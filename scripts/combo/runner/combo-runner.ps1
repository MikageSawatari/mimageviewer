# S1 runner: executes only in the disposable Sandbox, in kit case order.
[CmdletBinding()]
param([Parameter(Mandatory = $true)][DateTimeOffset]$GuestDeadlineUtc,
    [ValidateRange(1, 86400)][int]$CaseTimeoutSeconds = 180)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot '..\scripts\combo\Nightly.ps1')
# Refuse before writing, launching helpers, or requesting shutdown.
Assert-ComboGuestBoundary -ScriptPath $PSCommandPath -ScriptName 'combo-runner.ps1'
$in = 'C:\Users\WDAGUtilityAccount\Desktop\in'
$out = 'C:\Users\WDAGUtilityAccount\Desktop\out'
$runRoot = 'C:\combo-run'
$started = [DateTimeOffset]::UtcNow.ToString('o')
$state = 'runner-error'; $reasons = @(); $trials = @(); $kit = $null; $machine = ''; $process = $null
function Note([string]$Message) { Add-Content -LiteralPath (Join-Path $out 'runner.txt') -Value ("{0:o} {1}" -f [DateTimeOffset]::UtcNow, $Message) -Encoding UTF8 }
try {
    $kit = Assert-ComboKit $in
    . (Join-Path $in 'scripts\combo\Judge.ps1')
    . (Join-Path $PSScriptRoot 'Desktop.ps1')
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    Note ("user={0} pid={1} session={2} elevatedAdmin={3}; vGPU=Disable; guest_deadline={4:o}" -f $env:USERNAME, $PID, (Get-Process -Id $PID).SessionId, $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator), $GuestDeadlineUtc)
    if (Test-Path -LiteralPath $runRoot) { throw 'Disposable run root already exists; refusing reuse.' }
    $null = New-Item -ItemType Directory -Path $runRoot
    Add-Type -AssemblyName System.Windows.Forms
    $os = Get-CimInstance Win32_OperatingSystem
    $memory = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
    $preflight = Get-ComboDesktopPreflight
    $screens = @([Windows.Forms.Screen]::AllScreens | ForEach-Object { "$($_.DeviceName)=$($_.Bounds.Width)x$($_.Bounds.Height) at $($_.Bounds.X),$($_.Bounds.Y)" })
    $machine = "OS=$($os.Caption); version=$($os.Version); build=$($os.BuildNumber)`r`nScreens=$($screens -join '; ')`r`nDPI=$([ComboDesktop]::GetDpiForSystem()); memory_bytes=$memory; vGPU=Disable"
    Set-Content -LiteralPath (Join-Path $out 'machine.txt') -Value $machine -Encoding UTF8
    Copy-ComboTree (Join-Path $in 'build') (Join-Path $runRoot 'build')
    $null = Assert-ComboBuild (Join-Path $runRoot 'build')
    $exe = Join-Path $runRoot 'build\mimageviewer.exe'
    $repoRoot = (Get-Content -LiteralPath (Join-Path $in 'build-repo-root.txt') -Encoding UTF8 -Raw).Trim()
    $drive = Split-Path -Qualifier $repoRoot
    if (-not (Test-Path -LiteralPath ($drive + '\'))) {
        $backing = 'C:\combo-drive-' + $drive.TrimEnd(':')
        Assert-ComboNoReparsePath $backing
        $null = New-Item -ItemType Directory -Path $backing
        & subst.exe $drive $backing
        if ($LASTEXITCODE -ne 0) { throw "subst failed for $drive" }
        Note "subst $drive -> $backing"
    }
    $evidenceRoot = Join-Path $repoRoot 'target\ui-smoke-runs'
    Assert-ComboNoReparsePath $evidenceRoot
    $null = New-Item -ItemType Directory -Path $evidenceRoot -Force
    $index = 0
    $state = 'completed'
    foreach ($case in $kit.cases) {
        # Reserve time for dump delivery, evidence collection and shutdown.
        if (-not (Test-ComboTrialBudget -NowUtc ([DateTimeOffset]::UtcNow) -GuestDeadlineUtc $GuestDeadlineUtc -CaseTimeoutSeconds $CaseTimeoutSeconds)) {
            $state = 'deadline'; $reasons += 'Guest deadline cannot fit a complete trial plus 45 seconds collection reserve.'; break
        }
        $index++
        $name = '{0:D3}-{1}' -f $index, $case.name
        $caseDir = Join-Path $runRoot "trials\$name"
        $data = Join-Path $caseDir 'data'
        $dumpDir = Join-Path $caseDir 'dumps'
        $evidence = Join-Path $evidenceRoot ('nightly-' + [Guid]::NewGuid().ToString('N'))
        foreach ($path in @($caseDir, $data, $dumpDir, $evidence)) {
            Assert-ComboNoReparsePath $path
            if (Test-Path -LiteralPath $path) { throw "Trial directory already exists: $path" }
            $null = New-Item -ItemType Directory -Path $path -Force
        }
        Set-Content -LiteralPath (Join-Path $data '.disposable-smoke-data') -Value 'mimageviewer-disposable-smoke-v1;test-script=true' -Encoding ASCII
        Copy-ComboTree (Resolve-ComboKitPath $in $case.fixture) (Join-Path $caseDir 'fixture')
        Copy-Item -LiteralPath (Resolve-ComboKitPath $in $case.settings) -Destination (Join-Path $caseDir 'settings-override.json')
        Write-ComboJson (Join-Path $out 'active-trial.json') ([ordered]@{ name = $name; data = $data; evidence = $evidence })
        $preflight = Get-ComboDesktopPreflight
        Write-ComboJson (Join-Path $caseDir 'desktop-preflight.json') $preflight
        Note ("[$name] preflight=" + ($preflight | ConvertTo-Json -Compress))
        $code = $null; $killed = $false; $facts = $null
        $before = @(Get-ChildItem -LiteralPath 'C:\combo-dumps' -File | ForEach-Object FullName)
        if (-not $preflight.ok) {
            $verdict = [pscustomobject]@{ Verdict = 'Environment'; Reasons = @('Input desktop preflight mismatch or unavailable; product not started.') + @($preflight.errors) }
        } else {
            if (-not (Test-ComboTrialBudget -NowUtc ([DateTimeOffset]::UtcNow) -GuestDeadlineUtc $GuestDeadlineUtc -CaseTimeoutSeconds $CaseTimeoutSeconds)) {
                $state = 'deadline'; $reasons += 'Guest deadline budget exhausted during trial preparation; product not started.'; break
            }
            $arguments = @('--perf-log', '--data-dir', $data, '--test-script', (Resolve-ComboKitPath $in $case.script),
                '--test-evidence-dir', $evidence, '--settings-override', (Join-Path $caseDir 'settings-override.json'), (Join-Path $caseDir 'fixture'))
            # Quote each path: a compiled repository path may contain spaces.
            $arguments = @($arguments | ForEach-Object { '"' + $_ + '"' })
            $process = Start-Process -FilePath $exe -ArgumentList $arguments -PassThru
            $null = $process.Handle
            Note "[$name] started pid=$($process.Id)"
            if (-not $process.WaitForExit($CaseTimeoutSeconds * 1000)) {
                $killed = $true; $process.Kill()
                if (-not $process.WaitForExit(10000)) { throw 'Exact product PID did not exit after timeout kill.' }
            }
            $code = [int64]$process.ExitCode
            $process.Dispose(); $process = $null
            Start-Sleep -Seconds 3
            Get-ChildItem -LiteralPath 'C:\combo-dumps' -File | Where-Object { $before -notcontains $_.FullName } | Copy-Item -Destination $dumpDir
            $facts = Get-ComboRunFacts -DataDir $data -EvidenceDir $evidence -ExitCode $code -KilledByRunner $killed -DumpDir $dumpDir
            $verdict = Get-ComboVerdict -Facts $facts
        }
        $record = $null; $recordStatus = 'Missing'; $dumpCount = 0
        if ($null -ne $facts) { $record = $facts.ExitRecord; $recordStatus = $facts.ExitRecordStatus; $dumpCount = @($facts.DumpFiles).Count }
        $trial = [pscustomobject][ordered]@{
            name = $name; verdict = $verdict.Verdict; reasons = @($verdict.Reasons); exit_code = $code; killed_by_runner = $killed
            exit_record = $record; exit_record_status = $recordStatus; exit_record_count = [int](Test-Path -LiteralPath (Join-Path $evidence 'exit-record.json'))
            dump_count = $dumpCount; desktop_preflight = $preflight; artifacts = "guest/trials/$name"
        }
        Copy-ComboTree $evidence (Join-Path $caseDir 'evidence')
        Copy-ComboTree $caseDir (Join-Path $out "trials\$name")
        $trials += $trial
        $null = Write-ComboSummary -OutputDir $out -State 'running' -Trials $trials -Kit $kit -Machine $machine -StartedUtc $started -EndedUtc ([DateTimeOffset]::UtcNow.ToString('o'))
        Note "[$name] exit=$code verdict=$($verdict.Verdict); $($verdict.Reasons -join '; ')"
        if ($verdict.Verdict -cin @('Crash', 'ShutdownHang') -or $killed -or
            ($recordStatus -ceq 'Valid' -and $record.path -ceq 'forced-watchdog')) {
            $state = 'aborted'; $reasons += 'Abnormal termination: stop this batch; no retry.'; break
        }
    }
} catch {
    $state = 'runner-error'; $reasons += $_.Exception.Message
    Note "ERROR: $($_.Exception.Message)"
} finally {
    if ($null -ne $process) {
        try { if (-not $process.HasExited) { $process.Kill(); $null = $process.WaitForExit(10000) } }
        catch { $reasons += "Product cleanup failed: $($_.Exception.Message)" }
        $process.Dispose()
    }
    $null = Write-ComboSummary -OutputDir $out -State $state -Trials $trials -Kit $kit -Machine $machine -StartedUtc $started -EndedUtc ([DateTimeOffset]::UtcNow.ToString('o'))
    Note "Batch: $state"
    Set-Content -LiteralPath (Join-Path $out 'done.txt') -Value $state -Encoding ASCII
    & shutdown.exe /s /t 2 | Out-Null
}
