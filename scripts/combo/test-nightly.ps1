# Noninteractive S1 tests. Never launch mIV, Windows Sandbox, or task registration.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Nightly.ps1')
. (Join-Path $PSScriptRoot 'runner\Desktop.ps1')
$script:checks = 0
function Assert-Nightly {
    param([bool]$Condition, [string]$Message)
    $script:checks++
    if (-not $Condition) { throw "FAILED: $Message" }
}
function Assert-NightlyThrows {
    param([scriptblock]$Action, [string]$Message)
    $threw = $false
    try { $null = & $Action } catch { $threw = $true }
    Assert-Nightly $threw $Message
}
function Invoke-NightlyPowerShellFile {
    param([string]$Script, [string[]]$Arguments = @(), [string]$WorkingDirectory)
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = Join-Path $PSHOME 'powershell.exe'
    $values = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Script) + $Arguments
    $info.Arguments = (@($values | ForEach-Object { ConvertTo-ComboWindowsArgument $_ }) -join ' ')
    $info.WorkingDirectory = $WorkingDirectory; $info.UseShellExecute = $false; $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true; $info.RedirectStandardError = $true
    $child = [Diagnostics.Process]::Start($info)
    try {
        if (-not $child.WaitForExit(30000)) { $child.Kill(); throw 'Default-input child timed out.' }
        return [pscustomobject]@{ ExitCode = $child.ExitCode; Output = $child.StandardOutput.ReadToEnd(); Error = $child.StandardError.ReadToEnd() }
    } finally { $child.Dispose() }
}
$parent = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\target\combo-nightly-tests'))
$testRoot = Join-Path $parent ([Guid]::NewGuid().ToString('N'))
try {
    $null = New-Item -ItemType Directory -Path $testRoot -Force
    Assert-Nightly ($PSVersionTable.PSVersion.Major -eq 5 -and $PSVersionTable.PSVersion.Minor -eq 1) 'running Windows PowerShell 5.1'
    $defaultRepo = Join-Path $testRoot 'default input repo'
    $defaultCombo = Join-Path $defaultRepo 'scripts\combo'
    $null = New-Item -ItemType Directory -Path $defaultCombo -Force
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Nightly.ps1') -Destination $defaultCombo
    $defaults = Invoke-NightlyPowerShellFile -Script (Join-Path $PSScriptRoot 'tests\Invoke-DefaultInputs.ps1') -Arguments @('-Mode', 'Stage', '-ComboRoot', $defaultCombo) -WorkingDirectory $testRoot
    Assert-Nightly ($defaults.ExitCode -eq 0) "default stage resolver through -File: $($defaults.Error)"
    $resolved = $defaults.Output | ConvertFrom-Json
    Assert-Nightly ($resolved.repo -ceq $defaultRepo -and $resolved.build_repo_root -ceq $defaultRepo) 'omitted BuildRepoRoot resolves relative to script, not working directory'
    Assert-Nightly ($resolved.package -ceq (Join-Path $defaultRepo 'target\portable-smoke-package')) 'omitted Package resolves to the repository package'
    # The real -File entry point must bind its omitted parameters successfully.
    # An existing destination stops it before any build is read or kit is copied.
    $entry = Invoke-NightlyPowerShellFile -Script (Join-Path $PSScriptRoot 'stage-nightly-kit.ps1') -Arguments @('-Destination', $testRoot) -WorkingDirectory $testRoot
    Assert-Nightly ($entry.ExitCode -ne 0 -and $entry.Error.Contains('Destination already exists.')) 'stage -File with omitted Package/BuildRepoRoot reaches its body'
    $status = Invoke-NightlyPowerShellFile -Script (Join-Path $PSScriptRoot 'register-nightly-task.ps1') -Arguments @('-Action', 'Status', '-TaskName', ('mIV-defaults-test-' + [Guid]::NewGuid().ToString('N'))) -WorkingDirectory $testRoot
    Assert-Nightly ($status.ExitCode -eq 0) "register Status -File without HostScript: $($status.Error)"
    Assert-Nightly ($status.Output.Contains('Host script: ' + (Join-Path $PSScriptRoot 'combo-host.ps1'))) 'Status resolves omitted HostScript before querying (no registration)'
    foreach ($test in @(
        @('2026-11-08T01:00:00', '01:00', '07:00', 'ready'),
        @('2026-11-08T03:00:00', '01:00', '07:00', 'ready'),
        @('2026-11-08T06:25:00', '01:00', '07:00', 'ready'),
        @('2026-11-08T06:25:01', '01:00', '07:00', 'insufficient-window'),
        @('2026-11-08T06:30:00', '01:00', '07:00', 'insufficient-window'),
        @('2026-11-08T06:30:01', '01:00', '07:00', 'insufficient-window'),
        @('2026-11-08T00:59:59', '01:00', '07:00', 'outside-window'),
        @('2026-11-08T07:00:00', '01:00', '07:00', 'outside-window'),
        @('2026-11-08T13:00:00', '01:00', '07:00', 'outside-window'),
        @('2026-11-08T23:30:00', '23:00', '07:00', 'ready'),
        @('2026-11-09T00:30:00', '23:00', '07:00', 'ready'),
        @('2026-11-09T06:45:00', '23:00', '07:00', 'insufficient-window'),
        @('2026-11-09T07:00:00', '23:00', '07:00', 'outside-window'),
        @('2026-11-09T22:30:00', '23:00', '07:00', 'outside-window')
    )) {
        $window = Get-ComboWindow -Now ([datetime]$test[0]) -Start $test[1] -End $test[2]
        Assert-Nightly ($window.Reason -ceq $test[3]) "window $($test -join ',')"
        Assert-Nightly ($window.Allowed -eq ($test[3] -eq 'ready')) 'window allowed corresponds to reason'
    }
    $window = Get-ComboWindow -Now ([datetime]'2026-11-08T23:30:00') -Start '23:00' -End '07:00'
    Assert-Nightly ($window.Deadline -eq [datetime]'2026-11-09T07:00:00') 'overnight end uses next day'
    $window = Get-ComboWindow -Now ([datetime]'2026-11-09T00:30:00') -Start '23:00' -End '07:00'
    Assert-Nightly ($window.Deadline -eq [datetime]'2026-11-09T07:00:00') 'post-midnight uses current end'
    $window = Get-ComboWindow -Now ([datetime]'2026-11-09T01:05:00')
    Assert-Nightly (($window.Deadline - [datetime]'2026-11-09T01:05:00').TotalMinutes -eq 355) 'task trigger has 5h55m until hard window end'
    foreach ($now in @('2026-11-08T12:00:00', '2026-11-08T06:59:00')) {
        $window = Get-ComboWindow -Now ([datetime]$now) -RunNow
        Assert-Nightly ($window.Allowed -and $window.BatchDeadline -eq ([datetime]$now).AddMinutes(30)) 'RunNow bypasses window only; batch cap remains'
    }
    foreach ($test in @(
        @('2026-11-08T01:00:00', 354, $false, $true, '2026-11-08T06:54:00'),
        @('2026-11-08T01:01:00', 354, $false, $true, '2026-11-08T06:55:00'),
        @('2026-11-08T01:01:01', 354, $false, $false, '2026-11-08T06:55:00'),
        @('2026-11-08T01:05:00', 354, $false, $false, '2026-11-08T06:55:00'),
        @('2026-11-08T01:05:00', 350, $false, $true, '2026-11-08T06:55:00'),
        @('2026-11-08T01:05:00', 354, $true, $true, '2026-11-08T06:59:00'),
        @('2026-11-08T12:00:00', 354, $true, $true, '2026-11-08T17:54:00')
    )) {
        $window = Get-ComboWindow -Now ([datetime]$test[0]) -BatchMinutes $test[1] -RunNow:$test[2]
        Assert-Nightly ($window.Allowed -eq $test[3]) "cleanup-inclusive admission: $($test -join ',')"
        Assert-Nightly ($window.BatchDeadline -eq [datetime]$test[4]) "cleanup-inclusive batch deadline: $($test -join ',')"
        if ($window.Allowed -and -not $test[2]) { Assert-Nightly (($window.Deadline - $window.BatchDeadline).TotalMinutes -ge 5) 'accepted batch leaves five minutes for cleanup' }
    }
    Assert-NightlyThrows { Get-ComboWindow -Start '7:00' } 'reject ambiguous time'
    Assert-NightlyThrows { Get-ComboWindow -Start '25:00' } 'reject invalid time'
    Assert-NightlyThrows { Get-ComboWindow -Start '01:00' -End '01:00' } 'reject empty window'

    $heartbeatDeadline = [DateTimeOffset]'2026-11-08T06:00:00Z'
    foreach ($seconds in @(-61, -60, -1, 0, 1)) {
        foreach ($done in @($false, $true)) {
            $shutdown = Test-ComboHeartbeatShutdown -NowUtc $heartbeatDeadline.AddSeconds($seconds) -GuestDeadlineUtc $heartbeatDeadline -Done $done
            Assert-Nightly ($shutdown -eq (-not $done -and $seconds -ge 0)) "heartbeat boundary: delta=$seconds done=$done"
        }
    }
    Assert-Nightly (Test-ComboHeartbeatShutdown -NowUtc ([DateTimeOffset]'2026-11-08T15:00:00+09:00') -GuestDeadlineUtc $heartbeatDeadline -Done $false) 'heartbeat compares instants across time zones'
    foreach ($remaining in @(226, 225, 224, 180, 45, 0)) {
        $admit = Test-ComboTrialBudget -NowUtc $heartbeatDeadline.AddSeconds(-$remaining) -GuestDeadlineUtc $heartbeatDeadline -CaseTimeoutSeconds 180
        Assert-Nightly ($admit -eq ($remaining -ge 225)) "runner uses guest deadline and reserves 45 seconds: remaining=$remaining"
    }
    $batchDeadline = $heartbeatDeadline.AddSeconds(60)
    Assert-Nightly (-not (Test-ComboTrialBudget -NowUtc $batchDeadline.AddSeconds(-225) -GuestDeadlineUtc $heartbeatDeadline -CaseTimeoutSeconds 180)) 'trial fitting host deadline but not guest deadline is refused'
    $admittedAt = $heartbeatDeadline.AddSeconds(-225)
    Assert-Nightly ($admittedAt.AddSeconds(180 + 45) -eq $heartbeatDeadline) 'admitted timeout plus collection ends at heartbeat deadline'

    # Exercise the exact task argument builder through a real child process.
    # These children only serialize their received parameters; no task is made.
    $receiver = Join-Path $testRoot 'path with spaces\Receive-TaskArguments.ps1'
    $null = New-Item -ItemType Directory -Path (Split-Path -Parent $receiver)
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'tests\Receive-TaskArguments.ps1') -Destination $receiver
    foreach ($rootValue in @('C:\', 'C:\miv-combo\', 'C:\space in path', 'C:\space in path\', 'C:\two trailing slashes\\',
        'quote"inside', 'slash\"quote', 'slashes\\"quote\', '')) {
        $info = New-Object Diagnostics.ProcessStartInfo
        $info.FileName = Join-Path $PSHOME 'powershell.exe'
        $info.Arguments = New-ComboTaskArguments -HostScript $receiver -Root $rootValue -WindowStart '02:03' -WindowEnd '06:07' -BatchMinutes 31 -CaseTimeoutSeconds 181
        $info.UseShellExecute = $false; $info.CreateNoWindow = $true
        $info.RedirectStandardOutput = $true; $info.RedirectStandardError = $true
        $child = [Diagnostics.Process]::Start($info)
        try {
            if (-not $child.WaitForExit(15000)) { $child.Kill(); throw 'Argument receiver child timed out.' }
            $receivedText = $child.StandardOutput.ReadToEnd()
            $childError = $child.StandardError.ReadToEnd()
            Assert-Nightly ($child.ExitCode -eq 0) "argument receiver exited normally: $childError"
            $received = $receivedText | ConvertFrom-Json
            Assert-Nightly ($received.root -ceq $rootValue) "Windows argument roundtrip: [$rootValue] -> [$($received.root)]"
            Assert-Nightly ($received.window_start -ceq '02:03' -and $received.window_end -ceq '06:07' -and
                $received.batch_minutes -eq 31 -and $received.case_timeout_seconds -eq 181) 'following task arguments stay separate'
        } finally { $child.Dispose() }
    }

    # Stage a genuine S1 layout, but with a text stand-in executable. Only Python runs.
    $package = Join-Path $testRoot 'fake-package'
    $kitRoot = Join-Path $testRoot 'kit'
    $null = New-Item -ItemType Directory -Path $package
    [IO.File]::WriteAllText((Join-Path $package 'mimageviewer.exe'), 'TEST FILE ONLY - NOT AN EXECUTABLE')
    Write-ComboJson (Join-Path $package '.test-script-build.json') ([ordered]@{
        schema_version = 1; artifact_flavor = 'portable-test-script'; features = @('portable', 'test-script')
        source_head = ('a' * 40); core_sha256 = (Get-FileHash -LiteralPath (Join-Path $package 'mimageviewer.exe')).Hash.ToLowerInvariant()
    })
    $buildRepo = 'G:\build path\mimageviewer'
    $stageOutput = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'stage-nightly-kit.ps1') -Package $package -Destination $kitRoot -BuildRepoRoot $buildRepo 2>&1
    Assert-Nightly ($LASTEXITCODE -eq 0) "stage fake package: $($stageOutput | Out-String)"
    $kit = Assert-ComboKit $kitRoot
    Assert-Nightly ($kit.schema -eq 1 -and $kit.vgpu -ceq 'Disable' -and $kit.build.source_head -ceq ('a' * 40)) 'valid kit and build identity'
    Assert-Nightly ($kit.source_commit -match '^[0-9a-f]{40}$' -and $kit.created_utc) 'kit source and timestamp'
    Assert-Nightly ((Get-Content -LiteralPath (Join-Path $kitRoot 'build-repo-root.txt') -Raw -Encoding UTF8) -ceq $buildRepo) 'build repository path preserves spaces'
    $actual = @(Get-ComboTreeFiles $kitRoot)
    Assert-Nightly ($actual.Count -eq @($kit.files).Count + 1) 'inventory covers all files except kit.json itself'
    $settings = Get-Content -LiteralPath (Join-Path $kitRoot 'cases\multi-window-stills\settings-override.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-Nightly ($settings.detached_viewer_open_images_in_window -and $settings.auto_fullscreen_image_folders -and
        $settings.default_spread_mode -ceq 'LtrCover' -and $settings.default_reading_flow -ceq 'Paged' -and
        $settings.singleton_spread_first_enabled -and $settings.singleton_spread_last_enabled -and $settings.sidecar_backup_enabled) 'all ui-smoke settings overrides'
    Assert-Nightly (@(Get-ChildItem -LiteralPath (Join-Path $kitRoot 'cases\multi-window-stills\fixture') -Directory).Count -eq 2) 'fixture has exactly two root entries'
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead((Join-Path $kitRoot 'cases\multi-window-stills\fixture\z-zip\book.zip'))
    try { Assert-Nightly ($zip.Entries.Count -eq 3) 'generated ZIP has three pages' } finally { $zip.Dispose() }
    $snapshot = Join-Path $testRoot 'snapshot'
    Copy-ComboTree $kitRoot $snapshot
    $null = Assert-ComboKit $snapshot
    Assert-Nightly $true 'copied kit is independently verified'
    Assert-NightlyThrows { Copy-ComboTree $kitRoot $snapshot } 'copy refuses overwrite'
    $changed = Join-Path $kitRoot 'combo-kit.marker'
    $original = [IO.File]::ReadAllBytes($changed)
    [IO.File]::WriteAllText($changed, 'changed')
    Assert-NightlyThrows { Assert-ComboKit $kitRoot } 'detect modified file'
    [IO.File]::WriteAllBytes($changed, $original)
    $missing = Join-Path $kitRoot 'build-repo-root.txt'
    $original = [IO.File]::ReadAllBytes($missing)
    Remove-Item -LiteralPath $missing
    Assert-NightlyThrows { Assert-ComboKit $kitRoot } 'detect missing file'
    [IO.File]::WriteAllBytes($missing, $original)
    $extra = Join-Path $kitRoot 'unlisted.txt'
    [IO.File]::WriteAllText($extra, 'extra')
    Assert-NightlyThrows { Assert-ComboKit $kitRoot } 'detect extra file'
    Remove-Item -LiteralPath $extra
    $manifestPath = Join-Path $kitRoot 'kit.json'
    $original = [IO.File]::ReadAllBytes($manifestPath)
    $changedKit = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $changedKit.files[0].path = '../escape'
    Write-ComboJson $manifestPath $changedKit
    Assert-NightlyThrows { Assert-ComboKit $kitRoot } 'reject inventory traversal'
    [IO.File]::WriteAllBytes($manifestPath, $original)
    $changedKit = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $changedKit.files += $changedKit.files[0]
    Write-ComboJson $manifestPath $changedKit
    Assert-NightlyThrows { Assert-ComboKit $kitRoot } 'reject duplicate inventory'
    [IO.File]::WriteAllBytes($manifestPath, $original)
    $changedKit = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $changedKit.vgpu = 'Enable'
    Write-ComboJson $manifestPath $changedKit
    Assert-NightlyThrows { Assert-ComboKit $kitRoot } 'reject vGPU Enable metadata'
    [IO.File]::WriteAllBytes($manifestPath, $original)
    foreach ($badPath in @('/absolute', 'C:/absolute', 'a/../b', 'a//b', 'a\\b', 'a/file:stream', 'a/alias.', 'a/space ')) {
        Assert-NightlyThrows { Resolve-ComboKitPath $kitRoot $badPath } "reject path $badPath"
    }
    $null = Assert-ComboKit $kitRoot
    $manifest = Join-Path $package '.test-script-build.json'
    $badBuild = Get-Content -LiteralPath $manifest -Raw -Encoding UTF8 | ConvertFrom-Json
    $badBuild.features = @('portable')
    Write-ComboJson $manifest $badBuild
    Assert-NightlyThrows { Assert-ComboBuild $package } 'reject build without test-script feature'
    $badBuild.features = @('portable', 'test-script')
    $badBuild.core_sha256 = '0' * 64
    Write-ComboJson $manifest $badBuild
    Assert-NightlyThrows { Assert-ComboBuild $package } 'reject build whose core hash differs'

    $inputPath = Join-Path $testRoot 'in & input'
    $outputPath = Join-Path $testRoot 'out & output'
    [xml]$wsb = New-ComboWsb -InputDir $inputPath -OutputDir $outputPath -GuestDeadlineUtc ([DateTimeOffset]'2026-11-08T05:59:00Z') -CaseTimeoutSeconds 181
    $maps = @($wsb.Configuration.MappedFolders.MappedFolder)
    Assert-Nightly ($maps.Count -eq 2) 'exactly two mapped folders'
    Assert-Nightly ($maps[0].HostFolder -ceq $inputPath -and $maps[0].ReadOnly -ceq 'true') 'input snapshot is read-only; XML escaping roundtrip'
    Assert-Nightly ($maps[1].HostFolder -ceq $outputPath -and $maps[1].ReadOnly -ceq 'false') 'output is writable'
    Assert-Nightly ($maps[0].SandboxFolder -ceq 'C:\Users\WDAGUtilityAccount\Desktop\in' -and $maps[1].SandboxFolder -ceq 'C:\Users\WDAGUtilityAccount\Desktop\out') 'fixed guest mapped paths'
    foreach ($setting in @('Networking', 'ClipboardRedirection', 'vGPU')) { Assert-Nightly ($wsb.Configuration.$setting -ceq 'Disable') "WSB $setting disabled" }
    Assert-Nightly ($wsb.Configuration.MemoryInMB -ceq '8192') 'WSB memory fixed'
    Assert-Nightly ($wsb.Configuration.LogonCommand.Command -match 'combo-logon.ps1 -GuestDeadlineUtc 2026-11-08T05:59:00.0000000Z -CaseTimeoutSeconds 181') 'WSB passes explicit guest deadline and case limit'

    $desktop = [pscustomobject]@{ session = 1; foreground_session = 1; thread_desktop = 'Default'; input_desktop = 'Default'; foreground_desktop = 'Default'; foreground_pid = 123; errors = @() }
    Assert-Nightly ([bool](Test-ComboDesktopFacts $desktop)) 'desktop match'
    foreach ($field in @('foreground_session', 'thread_desktop', 'input_desktop', 'foreground_desktop', 'foreground_pid', 'errors')) {
        $bad = $desktop.PSObject.Copy()
        switch ($field) {
            'foreground_session' { $bad.$field = 2 }
            'foreground_pid' { $bad.$field = 0 }
            'errors' { $bad.$field = @('OpenInputDesktop failed') }
            default { $bad.$field = 'Other' }
        }
        Assert-Nightly (-not (Test-ComboDesktopFacts $bad)) "desktop rejects $field mismatch/unavailable"
    }

    # Reports are generated from fake result directories, with no host event API.
    foreach ($case in @('Success', 'Failure', 'sandbox-gone', 'batch-timeout', 'outside-window', 'sandbox-busy')) {
        $dir = Join-Path $testRoot "results\$case"
        $null = New-Item -ItemType Directory -Path $dir -Force
        $state = $case; $trials = @()
        if ($case -cin @('Success', 'Failure')) {
            $state = 'completed'
            $trials = @([pscustomobject]@{
                name = '001-multi-window-stills'; verdict = $case; reasons = @("fake $case reason"); exit_code = [int]($case -eq 'Failure')
                exit_record = @{ path = 'run-native-return'; finished_kind = $case }; exit_record_count = 1; dump_count = 0
                desktop_preflight = $desktop; artifacts = 'guest/trials/001-multi-window-stills'
            })
            $null = Write-ComboSummary -OutputDir $dir -State $state -Trials $trials -Kit $kit -Machine 'OS=fake; Screens=1920x1080; DPI=96; memory_bytes=8192' -StartedUtc 'start' -EndedUtc 'end'
        }
        $null = Write-ComboReport -ResultDir $dir -State $state -StartedUtc 'start' -EndedUtc 'end' -Kit $kit -Reasons @("fake $case reason") -GuestKernelCrash ($case -eq 'sandbox-gone')
        $summary = Get-Content -LiteralPath (Join-Path $dir 'summary.json') -Encoding UTF8 -Raw | ConvertFrom-Json
        $report = Get-Content -LiteralPath (Join-Path $dir 'report.txt') -Encoding UTF8 -Raw
        Assert-Nightly ($summary.schema -eq 1 -and $summary.batch_state -ceq $state -and $summary.vgpu -ceq 'Disable') "$case summary metadata"
        Assert-Nightly (@($summary.trials).Count -eq $trials.Count) "$case trial count"
        Assert-Nightly ($report.Contains("Batch: $state") -and $report.Contains('Start: start') -and $report.Contains('End: end') -and $report.Contains($dir)) "$case report times, state, artifacts"
        Assert-Nightly ($report.Contains($kit.build.source_head) -and $report.Contains($kit.build.core_sha256) -and $report.Contains("fake $case reason")) "$case report identity and reason"
        if ($trials.Count) {
            Assert-Nightly ($summary.trials[0].verdict -ceq $case -and $summary.trials[0].exit_record_count -eq 1 -and $summary.trials[0].dump_count -eq 0 -and $summary.machine.Contains('DPI=96')) "$case trial evidence and machine retained"
            Assert-Nightly ($report.Contains("Trial 001-multi-window-stills: $case")) "$case human verdict"
        }
        if ($case -eq 'sandbox-gone') { Assert-Nightly ($report.Contains('SANDBOX GONE') -and $report.Contains('GUEST KERNEL CRASH')) 'host VM and guest kernel crash clearly reported' }
    }
    $broken = Join-Path $testRoot 'broken-summary'
    $null = New-Item -ItemType Directory -Path $broken
    [IO.File]::WriteAllText((Join-Path $broken 'summary.json'), '{broken')
    $summary = Write-ComboReport -ResultDir $broken -State 'sandbox-gone' -StartedUtc 'start' -EndedUtc 'end'
    Assert-Nightly ($summary.batch_state -ceq 'sandbox-gone' -and ($summary.reasons -join ' ').Contains('unreadable')) 'broken guest evidence still produces a host report'

    # Invoke the real host script in a child PS 5.1 process with all OS-facing
    # operations replaced. No real process, event log or scheduler is touched.
    foreach ($case in @('Success', 'Failure', 'sandbox-gone', 'batch-timeout', 'outside-window', 'sandbox-busy', 'bad-done', 'bad-kit',
        'timeout-no-wsb', 'timeout-no-id', 'timeout-stop-failed', 'timeout-list-failed', 'timeout-ambiguous-id', 'timeout-baseline-failed',
        'ownership-race', 'no-marker-gone', 'marker-after-vm', 'guest-deadline-before', 'guest-deadline-after', 'gone-after-deadline', 'budget-insufficient',
        'new-client-after-ownership', 'reused-client-pid')) {
        $fakeRoot = Join-Path $testRoot "fake-host\$case"
        Copy-ComboTree $kitRoot (Join-Path $fakeRoot 'drop\kit')
        if ($case -eq 'bad-kit') { [IO.File]::WriteAllText((Join-Path $fakeRoot 'drop\kit\extra.txt'), 'unlisted') }
        $hostOutput = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'tests\Invoke-FakeHost.ps1') -Case $case -Root $fakeRoot -HostScript (Join-Path $PSScriptRoot 'combo-host.ps1') 2>&1
        $expectedExit = [int]($case -cnotin @('Success', 'Failure', 'marker-after-vm', 'new-client-after-ownership', 'reused-client-pid'))
        Assert-Nightly ($LASTEXITCODE -eq $expectedExit) "$case host exit expected $expectedExit; $($hostOutput | Out-String)"
        $stamp = (Get-Content -LiteralPath (Join-Path $fakeRoot 'results\latest.txt') -Raw -Encoding ASCII).Trim()
        $dir = Join-Path $fakeRoot "results\$stamp"
        $summary = Get-Content -LiteralPath (Join-Path $dir 'summary.json') -Raw -Encoding UTF8 | ConvertFrom-Json
        $expectedState = $case
        if ($case -cin @('Success', 'Failure', 'marker-after-vm', 'new-client-after-ownership', 'reused-client-pid')) { $expectedState = 'completed' }
        if ($case -eq 'bad-done') { $expectedState = 'runner-error' }
        if ($case -like 'timeout-*' -or $case -like 'guest-deadline-*' -or $case -eq 'ownership-race') { $expectedState = 'batch-timeout' }
        if ($case -in @('no-marker-gone', 'gone-after-deadline')) { $expectedState = 'sandbox-gone' }
        if ($case -eq 'budget-insufficient') { $expectedState = 'insufficient-window' }
        Assert-Nightly ($summary.batch_state -ceq $expectedState) "$case host state: $($summary.batch_state); $($summary.reasons -join '; ')"
        Assert-Nightly (Test-Path -LiteralPath (Join-Path $dir 'report.txt')) "$case host report exists"
        $reportText = Get-Content -LiteralPath (Join-Path $dir 'report.txt') -Raw -Encoding UTF8
        Assert-Nightly ($reportText.Contains("Batch: $expectedState")) "$case report agrees with summary classification"
        if ($case -cin @('outside-window', 'sandbox-busy', 'bad-kit', 'budget-insufficient')) {
            Assert-Nightly (-not (Test-Path -LiteralPath (Join-Path $fakeRoot 'fake-calls.txt'))) "$case neither launches nor stops Sandbox"
        } else {
            $hasGuest = $case -notin @('ownership-race', 'no-marker-gone')
            Assert-Nightly ((Test-Path -LiteralPath (Join-Path $dir 'guest\heartbeat.txt')) -eq $hasGuest) "$case raw output matches guest activity"
            $clients = @($summary.cleanup | Where-Object { $_.name -eq 'WindowsSandboxRemoteSession' })
            if ($hasGuest) { Assert-Nightly ($summary.machine.Contains('DPI=96')) "$case machine facts retained even without guest summary" }
            $calls = @(Get-Content -LiteralPath (Join-Path $fakeRoot 'fake-calls.txt') -Encoding ASCII)
            $vmStop = @($summary.cleanup | Where-Object { $_.name -eq 'Sandbox VM' })
            Assert-Nightly ($vmStop.Count -eq 1) "$case has one explicit VM cleanup record"
            $stopCalls = @($calls | Where-Object { $_ -like 'wsb stop*' })
            if ($case -cin @('timeout-no-wsb', 'timeout-no-id', 'timeout-list-failed', 'timeout-ambiguous-id', 'timeout-baseline-failed', 'ownership-race', 'no-marker-gone')) {
                Assert-Nightly ($stopCalls.Count -eq 0 -and $null -eq $vmStop[0].control.sandbox_id) "$case does not guess an ID or use another VM stop method"
                Assert-Nightly ($reportText.Contains($vmStop[0].output)) "$case reports why wsb stop was not available"
                Assert-Nightly ($clients.Count -eq 0 -and @($calls | Where-Object { $_ -like 'taskkill *' }).Count -eq 0) "$case never kills unowned windows or dialogs"
                Assert-Nightly ($reportText.Contains('ownership unconfirmed')) "$case explicitly reports missing ownership proof"
                if ($case -ne 'no-marker-gone') { Assert-Nightly (($summary.reasons -join ' ').Contains('Sandbox VM still present')) "$case reports the remaining VM" }
                if (-not $hasGuest) {
                    Assert-Nightly (@($calls | Where-Object { $_ -eq 'wsb list' }).Count -eq 1) "$case does not query or capture a new ID before a guest marker"
                    Assert-Nightly ($null -eq $vmStop[0].control.after_list -and $vmStop[0].status -ceq 'awaiting-guest') "$case leaves foreign VM ownership unconfirmed"
                }
            } else {
                if ($case -ne 'reused-client-pid') {
                    Assert-Nightly ($clients.Count -eq 1 -and $clients[0].pid -eq 900001 -and $clients[0].exit_code -eq 0) "$case records exact owned client cleanup PID and status"
                }
                $capturedClients = @($vmStop[0].control.clients)
                Assert-Nightly ($capturedClients.Count -eq 1 -and $capturedClients[0].pid -eq 900001 -and
                    [DateTimeOffset]$capturedClients[0].start_time_utc -eq ([datetime]'2026-11-08T02:59:00').ToUniversalTime()) "$case captures client PID and StartTime at ownership confirmation"
                Assert-Nightly ($stopCalls.Count -eq 1 -and $stopCalls[0] -ceq 'wsb stop --id aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee') "$case wsb stops captured new ID exactly once"
                Assert-Nightly ($vmStop[0].control.before_list.output.Contains('Stopped') -and $vmStop[0].control.after_list.output.Contains('Running')) "$case retains before/after list evidence"
                $listIndices = @(for ($i = 0; $i -lt $calls.Count; $i++) { if ($calls[$i] -eq 'wsb list') { $i } })
                $markerIndex = [array]::IndexOf($calls, 'guest-marker logon.txt')
                Assert-Nightly ($listIndices.Count -eq 2 -and $listIndices[0] -lt $markerIndex -and $listIndices[1] -gt $markerIndex) "$case confirms new ID only after the guest's marker"
                if ($case -eq 'timeout-stop-failed') {
                    Assert-Nightly ($vmStop[0].status -ceq 'stop-failed' -and $vmStop[0].exit_code -eq 9 -and $reportText.Contains('FAKE wsb stop failed')) 'failed wsb stop is recorded and reported'
                    Assert-Nightly (($summary.reasons -join ' ').Contains('Sandbox VM still present')) 'client cleanup does not replace failed VM stop'
                } else {
                    Assert-Nightly ($vmStop[0].status -ceq 'stop-requested' -and $vmStop[0].exit_code -eq 0) "$case wsb stop result recorded"
                    Assert-Nightly (-not ($summary.reasons -join ' ').Contains('Sandbox VM still present')) "$case VM removed by fake wsb stop"
                }
            }
            $killCalls = @($calls | Where-Object { $_ -like 'taskkill *' })
            $clientIndex = [array]::FindIndex([string[]]$calls, [Predicate[string]]{ param($line) $line -like 'taskkill *' })
            if ($killCalls.Count) {
                Assert-Nightly ($killCalls.Count -eq 1 -and $killCalls[0] -ceq 'taskkill /PID 900001 /F') "$case only kills the captured matching PID, without /T"
                Assert-Nightly ($clients[0].start_time_utc -ceq $vmStop[0].control.clients[0].start_time_utc) "$case only kills a matching StartTime"
                if ($stopCalls.Count) { Assert-Nightly ([array]::IndexOf($calls, $stopCalls[0]) -lt $clientIndex) "$case VM stop precedes client cleanup" }
            }
            if ($case -eq 'new-client-after-ownership') {
                $skipped = @($summary.cleanup | Where-Object { $_.pid -eq 900003 })
                Assert-Nightly ($skipped.Count -eq 1 -and $skipped[0].status -ceq 'client-skipped' -and $null -eq $skipped[0].exit_code) 'B window appearing after A ownership is left open'
                Assert-Nightly ($reportText.Contains('pid=900003') -and $reportText.Contains('not captured at ownership confirmation')) 'report explains why the new B window was not closed'
            }
            if ($case -eq 'reused-client-pid') {
                Assert-Nightly ($killCalls.Count -eq 0) 'reused PID never receives taskkill'
                Assert-Nightly ($clients.Count -eq 1 -and $clients[0].status -ceq 'client-skipped' -and $null -eq $clients[0].exit_code -and
                    $clients[0].start_time_utc -cne $vmStop[0].control.clients[0].start_time_utc) 'PID reuse detected by StartTime mismatch'
                Assert-Nightly ($reportText.Contains('pid=900001') -and $reportText.Contains('StartTime mismatch')) 'report explains skipped reused PID'
            }
            if ($case -eq 'batch-timeout' -or $case -like 'timeout-*') {
                $slept = ($calls | Where-Object { $_ -like 'fake-sleep *' } | ForEach-Object { [int]($_.Split(' ')[1]) } | Measure-Object -Sum).Sum
                Assert-Nightly ($slept -eq 92) "$case waits one 90-second deadline grace (plus 2-second polling), with no retry"
            }
            $config = Get-Content -LiteralPath (Join-Path $dir 'host-config.json') -Raw -Encoding UTF8 | ConvertFrom-Json
            $batchEnd = [DateTimeOffset]$config.batch_deadline_utc
            $guestEnd = [DateTimeOffset]$config.guest_deadline_utc
            Assert-Nightly (($batchEnd - $guestEnd).TotalSeconds -eq 60 -and $config.cleanup_budget_minutes -eq 5) "$case host sets one guest deadline 60 seconds before batch deadline"
            if ($case -like 'guest-deadline-*') {
                Assert-Nightly (($summary.reasons -contains 'guest self-shutdown at guest deadline') -and $reportText.Contains('guest self-shutdown at guest deadline')) "$case self-shutdown reason is present in summary and report"
                $ended = [DateTimeOffset]$summary.ended_utc
                Assert-Nightly (($case -eq 'guest-deadline-before' -and $ended -lt $batchEnd) -or ($case -eq 'guest-deadline-after' -and $ended -gt $batchEnd)) "$case disappearance is on the intended side of batch deadline"
                $slept = ($calls | Where-Object { $_ -like 'fake-sleep *' } | ForEach-Object { [int]($_.Split(' ')[1]) } | Measure-Object -Sum).Sum
                Assert-Nightly ($slept -eq 2) "$case does not wait again after VM disappearance"
            }
        }
        if ($case -cin @('Success', 'Failure')) {
            Assert-Nightly ($summary.trials[0].verdict -ceq $case) "$case keeps trial verdict (Failure still host exit 0)"
            $raw = Get-Content -LiteralPath (Join-Path $dir 'guest\summary.json') -Raw -Encoding UTF8 | ConvertFrom-Json
            Assert-Nightly ($raw.batch_state -ceq 'completed' -and $raw.PSObject.Properties.Name -notcontains 'cleanup') "$case raw guest summary is preserved"
        }
        if ($case -eq 'sandbox-gone') { Assert-Nightly $summary.guest_kernel_crash 'fake WER guest kernel crash detected' }
    }

    # Parse and ASCII-check scripts, without invoking any operational entry point.
    foreach ($file in @(Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1' -Recurse)) {
        $tokens = $null; $parseErrors = $null
        $ast = [Management.Automation.Language.Parser]::ParseFile($file.FullName, [ref]$tokens, [ref]$parseErrors)
        Assert-Nightly (@($parseErrors).Count -eq 0) "PS 5.1 parse: $($file.Name): $parseErrors"
        Assert-Nightly (@([IO.File]::ReadAllBytes($file.FullName) | Where-Object { $_ -gt 127 }).Count -eq 0) "ASCII: $($file.Name)"
        $dependent = @($ast.FindAll({
            param($node)
            $node -is [Management.Automation.Language.ParameterAst] -and $null -ne $node.DefaultValue -and
                @($node.DefaultValue.FindAll({
                    param($variable)
                    $variable -is [Management.Automation.Language.VariableExpressionAst] -and
                        $variable.VariablePath.UserPath -match '(^|:)(PSScriptRoot|MyInvocation)$'
                }, $true)).Count -gt 0
        }, $true))
        foreach ($parameter in $dependent) {
            $owner = $parameter.Parent
            while ($null -ne $owner -and $owner -isnot [Management.Automation.Language.FunctionDefinitionAst]) { $owner = $owner.Parent }
            Assert-Nightly ($file.Name -ceq 'Judge.ps1' -and $parameter.Name.VariablePath.UserPath -ceq 'AckFile' -and
                $null -ne $owner -and $owner.Name -ceq 'Get-ComboRunFacts') 'only the separately tested Judge function may use a source-dependent default'
        }
    }
    Write-Host "PASS: $script:checks checks (no mIV, Sandbox or scheduled task launched)"
} catch {
    Write-Host $_.Exception.Message
    Write-Host $_.ScriptStackTrace
    exit 1
} finally {
    if (Test-Path -LiteralPath $testRoot) {
        $resolved = [IO.Path]::GetFullPath($testRoot)
        if (-not $resolved.StartsWith($parent + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Refusing cleanup outside test parent.' }
        $null = @(Get-ComboTreeFiles $resolved)
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
exit 0
