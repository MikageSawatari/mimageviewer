# Function-only S1 support. Windows PowerShell 5.1; ASCII source only.
function Write-ComboJson {
    param([string]$Path, $Value)
    [IO.File]::WriteAllText($Path, ($Value | ConvertTo-Json -Depth 20), (New-Object Text.UTF8Encoding($false)))
}

function Resolve-ComboStageInputs {
    param([Parameter(Mandatory = $true)][ValidateNotNullOrEmpty()][string]$ScriptRoot,
        [string]$Package = '', [string]$BuildRepoRoot = '')
    $repo = [IO.Path]::GetFullPath((Join-Path $ScriptRoot '..\..'))
    if (-not $Package) { $Package = Join-Path $repo 'target\portable-smoke-package' }
    if (-not $BuildRepoRoot) { $BuildRepoRoot = $repo }
    return [pscustomobject]@{
        repo = $repo; package = [IO.Path]::GetFullPath($Package); build_repo_root = [IO.Path]::GetFullPath($BuildRepoRoot)
    }
}

function ConvertTo-ComboWindowsArgument {
    param([AllowEmptyString()][string]$Value)
    # CommandLineToArgvW/CRT rule: double backslashes before a quote and at
    # the end of a quoted argument; escape literal quotes with a backslash.
    $quoted = New-Object Text.StringBuilder
    $null = $quoted.Append('"')
    $slashes = 0
    foreach ($character in $Value.ToCharArray()) {
        if ($character -eq '\') { $slashes++; continue }
        if ($character -eq '"') {
            $null = $quoted.Append(('\' * ($slashes * 2 + 1)))
        } else { $null = $quoted.Append(('\' * $slashes)) }
        $null = $quoted.Append($character)
        $slashes = 0
    }
    $null = $quoted.Append(('\' * ($slashes * 2))).Append('"')
    return $quoted.ToString()
}

function New-ComboTaskArguments {
    param([string]$HostScript, [string]$Root, [string]$WindowStart = '01:00', [string]$WindowEnd = '07:00',
        [int]$BatchMinutes = 30, [int]$CaseTimeoutSeconds = 180)
    $values = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $HostScript, '-Root', $Root,
        '-WindowStart', $WindowStart, '-WindowEnd', $WindowEnd, '-BatchMinutes', $BatchMinutes, '-CaseTimeoutSeconds', $CaseTimeoutSeconds)
    return (@($values | ForEach-Object { ConvertTo-ComboWindowsArgument ([string]$_) }) -join ' ')
}

function Test-ComboHeartbeatShutdown {
    param([DateTimeOffset]$NowUtc, [DateTimeOffset]$GuestDeadlineUtc, [bool]$Done)
    return (-not $Done -and $NowUtc -ge $GuestDeadlineUtc)
}

function Test-ComboTrialBudget {
    param([DateTimeOffset]$NowUtc, [DateTimeOffset]$GuestDeadlineUtc,
        [ValidateRange(1, 86400)][int]$CaseTimeoutSeconds = 180)
    return (($GuestDeadlineUtc - $NowUtc).TotalSeconds -ge ($CaseTimeoutSeconds + 45))
}

function Get-ComboVmGoneVerdict {
    param([string]$HeartbeatPath)
    if ((Test-Path -LiteralPath $HeartbeatPath -PathType Leaf) -and
        (Select-String -LiteralPath $HeartbeatPath -SimpleMatch 'GUEST DEADLINE SHUTDOWN' -Quiet -Encoding UTF8)) {
        return [pscustomobject]@{ State = 'batch-timeout'; Reason = 'guest self-shutdown at guest deadline' }
    }
    return [pscustomobject]@{ State = 'sandbox-gone'; Reason = 'VM absent without done.txt (or never appeared within 120 seconds).' }
}

function Assert-ComboNoReparsePath {
    param([string]$Path)
    $current = [IO.Path]::GetFullPath($Path)
    while ($current) {
        if (Test-Path -LiteralPath $current) {
            $item = Get-Item -LiteralPath $current -Force -ErrorAction Stop
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point refused: $current" }
        }
        $parent = Split-Path -Parent $current
        if ($parent -eq $current) { break }
        $current = $parent
    }
}

function Get-ComboTreeFiles {
    param([string]$Root)
    Assert-ComboNoReparsePath $Root
    $pending = New-Object 'Collections.Generic.Stack[string]'
    $pending.Push([IO.Path]::GetFullPath($Root))
    while ($pending.Count -gt 0) {
        foreach ($item in @(Get-ChildItem -LiteralPath $pending.Pop() -Force -ErrorAction Stop)) {
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point refused: $($item.FullName)" }
            if ($item.PSIsContainer) { $pending.Push($item.FullName) } else { $item }
        }
    }
}

function Resolve-ComboKitPath {
    param([string]$Root, [string]$Relative)
    # Portable inventory names: no rooted paths, traversal, ADS, wildcards or aliases.
    if (-not $Relative -or $Relative -match '[\\:*?"<>|]' -or $Relative.StartsWith('/') -or
        @($Relative.Split('/') | Where-Object { -not $_ -or $_ -in @('.', '..') -or $_ -match '[. ]$' }).Count) {
        throw "Invalid kit relative path: $Relative"
    }
    $path = [IO.Path]::GetFullPath((Join-Path $Root $Relative))
    if (-not $path.StartsWith([IO.Path]::GetFullPath($Root).TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw "Path escapes kit: $Relative"
    }
    return $path
}

function Assert-ComboBuild {
    param([string]$Package)
    $null = @(Get-ComboTreeFiles $Package)
    $manifest = Get-Content -LiteralPath (Join-Path $Package '.test-script-build.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($manifest.schema_version -ne 1 -or $manifest.artifact_flavor -cne 'portable-test-script' -or
        @($manifest.features) -cnotcontains 'portable' -or @($manifest.features) -cnotcontains 'test-script' -or
        $manifest.source_head -notmatch '^[0-9a-f]{40}$' -or $manifest.core_sha256 -notmatch '^[0-9a-f]{64}$') {
        throw 'Invalid portable test-script build manifest.'
    }
    $hash = (Get-FileHash -LiteralPath (Join-Path $Package 'mimageviewer.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($hash -cne $manifest.core_sha256) { throw 'Package mimageviewer.exe does not match build manifest.' }
    return $manifest
}

function New-ComboKitManifest {
    param([string]$Root, [string]$SourceCommit, [bool]$SourceDirty = $false)
    $build = Assert-ComboBuild (Join-Path $Root 'build')
    $prefix = [IO.Path]::GetFullPath($Root).TrimEnd('\') + '\'
    $files = @(Get-ComboTreeFiles $Root | Sort-Object FullName | Where-Object { $_.FullName -ne (Join-Path $Root 'kit.json') } | ForEach-Object {
        [ordered]@{ path = $_.FullName.Substring($prefix.Length).Replace('\', '/'); sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
    })
    # kit.json inventories every other file. It cannot contain its own hash.
    $kit = [ordered]@{
        schema = 1; created_utc = [DateTimeOffset]::UtcNow.ToString('o'); source_commit = $SourceCommit; source_dirty = $SourceDirty
        build = [ordered]@{ source_head = $build.source_head; core_sha256 = $build.core_sha256 }
        vgpu = 'Disable'; cases = @([ordered]@{
            name = 'multi-window-stills'; script = 'cases/multi-window-stills/multi-window-stills.rhai'
            fixture = 'cases/multi-window-stills/fixture'; settings = 'cases/multi-window-stills/settings-override.json'
        }); files = $files
    }
    Write-ComboJson (Join-Path $Root 'kit.json') $kit
    return [pscustomobject]$kit
}

function Assert-ComboKit {
    param([string]$Root)
    $actual = @(Get-ComboTreeFiles $Root)
    $kit = Get-Content -LiteralPath (Join-Path $Root 'kit.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $created = [DateTimeOffset]::MinValue
    if ($kit.schema -ne 1 -or $kit.vgpu -cne 'Disable' -or $kit.source_commit -notmatch '^[0-9a-f]{40}$' -or
        -not [DateTimeOffset]::TryParse($kit.created_utc, [ref]$created) -or @($kit.cases).Count -ne 1) { throw 'Invalid S1 kit metadata.' }
    $case = $kit.cases[0]
    if ($case.name -cne 'multi-window-stills' -or $case.script -cne 'cases/multi-window-stills/multi-window-stills.rhai' -or
        $case.fixture -cne 'cases/multi-window-stills/fixture' -or $case.settings -cne 'cases/multi-window-stills/settings-override.json') {
        throw 'Unexpected S1 case definition.'
    }
    $listed = @{}
    foreach ($file in $kit.files) {
        $path = Resolve-ComboKitPath $Root $file.path
        if ($file.path -ieq 'kit.json' -or $listed.ContainsKey($file.path) -or $file.sha256 -notmatch '^[0-9a-f]{64}$') { throw 'Invalid or duplicate kit inventory entry.' }
        $listed[$file.path] = $true
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing kit file: $($file.path)" }
        if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() -cne $file.sha256) { throw "Kit hash mismatch: $($file.path)" }
    }
    $prefix = [IO.Path]::GetFullPath($Root).TrimEnd('\') + '\'
    foreach ($file in $actual) {
        $relative = $file.FullName.Substring($prefix.Length).Replace('\', '/')
        if ($relative -ine 'kit.json' -and -not $listed.ContainsKey($relative)) { throw "Extra kit file: $relative" }
    }
    foreach ($required in @('combo-kit.marker', 'build-repo-root.txt', 'runner/combo-logon.ps1', 'runner/combo-runner.ps1',
        'runner/combo-heartbeat.ps1', 'runner/Desktop.ps1', 'scripts/combo/Nightly.ps1', 'scripts/combo/Judge.ps1',
        'scripts/panic-log-functions.ps1', 'docs/panic-acknowledged.tsv', $case.script, $case.settings,
        'cases/multi-window-stills/fixture/a-folder/page-000.png', 'cases/multi-window-stills/fixture/a-folder/page-001.png',
        'cases/multi-window-stills/fixture/a-folder/page-002.png', 'cases/multi-window-stills/fixture/a-folder/mimageviewer.dat',
        'cases/multi-window-stills/fixture/z-zip/book.zip', 'cases/multi-window-stills/fixture/z-zip/mimageviewer.dat')) {
        if (-not $listed.ContainsKey($required)) { throw "Required kit file not inventoried: $required" }
    }
    if ((Get-Content -LiteralPath (Join-Path $Root 'combo-kit.marker') -Raw -Encoding ASCII).Trim() -cne 'miv-combo-nightly-s1') { throw 'Invalid kit marker.' }
    $build = Assert-ComboBuild (Join-Path $Root 'build')
    if ($kit.build.source_head -cne $build.source_head -or $kit.build.core_sha256 -cne $build.core_sha256) { throw 'Kit/build identity mismatch.' }
    $buildRoot = (Get-Content -LiteralPath (Join-Path $Root 'build-repo-root.txt') -Raw -Encoding UTF8).Trim()
    if ($buildRoot -notmatch '^[A-Za-z]:\\[^<>:"|?*]+$' -or $buildRoot -match '(^|\\)\.\.?($|\\)') { throw 'Build repository must be an absolute local drive path.' }
    return $kit
}

function Copy-ComboTree {
    param([string]$Source, [string]$Destination)
    $null = @(Get-ComboTreeFiles $Source)
    Assert-ComboNoReparsePath $Destination
    if (Test-Path -LiteralPath $Destination) {
        if (@(Get-ChildItem -LiteralPath $Destination -Force).Count) { throw "Copy destination is not empty: $Destination" }
    } else { $null = New-Item -ItemType Directory -Path $Destination -Force }
    Get-ChildItem -LiteralPath $Source -Force | Copy-Item -Destination $Destination -Recurse -Force -ErrorAction Stop
}

function Assert-ComboGuestBoundary {
    param([string]$ScriptPath, [string]$ScriptName)
    $inputDir = 'C:\Users\WDAGUtilityAccount\Desktop\in'
    $outputDir = 'C:\Users\WDAGUtilityAccount\Desktop\out'
    if ($env:USERNAME -ine 'WDAGUtilityAccount' -or $env:USERPROFILE -ine 'C:\Users\WDAGUtilityAccount' -or
        [IO.Path]::GetFullPath($ScriptPath) -ine (Join-Path $inputDir "runner\$ScriptName")) {
        throw 'REFUSED: not the fixed disposable Sandbox user/profile/script path.'
    }
    foreach ($path in @($inputDir, $outputDir)) {
        if (-not (Test-Path -LiteralPath $path -PathType Container)) { throw "REFUSED: missing mapped directory: $path" }
        $null = @(Get-ComboTreeFiles $path)
    }
    Assert-ComboNoReparsePath 'C:\combo-run'
    Assert-ComboNoReparsePath 'C:\combo-dumps'
    if ((Get-Content -LiteralPath (Join-Path $inputDir 'combo-kit.marker') -Raw -Encoding ASCII).Trim() -cne 'miv-combo-nightly-s1') {
        throw 'REFUSED: missing nightly kit marker.'
    }
}

function Get-ComboWindow {
    param([datetime]$Now = (Get-Date), [string]$Start = '01:00', [string]$End = '07:00',
        [ValidateRange(1, 1440)][int]$BatchMinutes = 30, [switch]$RunNow)
    foreach ($value in @($Start, $End)) {
        if ($value -notmatch '^([01][0-9]|2[0-3]):[0-5][0-9]$') { throw "Invalid time (HH:mm): $value" }
    }
    if ($Start -eq $End) { throw 'Window start and end must differ.' }
    $begin = $Now.Date.Add([TimeSpan]::Parse($Start))
    $finish = $Now.Date.Add([TimeSpan]::Parse($End))
    if ($finish -lt $begin) {
        if ($Now -lt $finish) { $begin = $begin.AddDays(-1) } else { $finish = $finish.AddDays(1) }
    }
    $inside = $Now -ge $begin -and $Now -lt $finish
    if ($RunNow) { $finish = $Now.AddMinutes($BatchMinutes) }
    $batchDeadline = $Now.AddMinutes($BatchMinutes)
    # Five minutes covers the 90-second grace, one wsb stop and collection.
    if (-not $RunNow -and $finish.AddMinutes(-5) -lt $batchDeadline) { $batchDeadline = $finish.AddMinutes(-5) }
    $reason = 'ready'
    if (-not $RunNow -and -not $inside) { $reason = 'outside-window' }
    elseif (-not $RunNow -and ($finish - $Now).TotalMinutes -lt ($BatchMinutes + 5)) { $reason = 'insufficient-window' }
    return [pscustomobject]@{ Allowed = ($reason -eq 'ready'); Reason = $reason; Deadline = $finish; BatchDeadline = $batchDeadline; Inside = $inside }
}

function New-ComboWsb {
    param([string]$InputDir, [string]$OutputDir, [DateTimeOffset]$GuestDeadlineUtc, [ValidateRange(1, 86400)][int]$CaseTimeoutSeconds = 180)
    $inputXml = [Security.SecurityElement]::Escape([IO.Path]::GetFullPath($InputDir))
    $outputXml = [Security.SecurityElement]::Escape([IO.Path]::GetFullPath($OutputDir))
    $deadline = $GuestDeadlineUtc.UtcDateTime.ToString('o')
    return @"
<Configuration>
  <MappedFolders>
    <MappedFolder><HostFolder>$inputXml</HostFolder><SandboxFolder>C:\Users\WDAGUtilityAccount\Desktop\in</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$outputXml</HostFolder><SandboxFolder>C:\Users\WDAGUtilityAccount\Desktop\out</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
  <Networking>Disable</Networking><ClipboardRedirection>Disable</ClipboardRedirection><vGPU>Disable</vGPU><MemoryInMB>8192</MemoryInMB>
  <LogonCommand><Command>powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\Users\WDAGUtilityAccount\Desktop\in\runner\combo-logon.ps1 -GuestDeadlineUtc $deadline -CaseTimeoutSeconds $CaseTimeoutSeconds</Command></LogonCommand>
</Configuration>
"@
}

function Get-ComboSandboxVm {
    # Window processes can outlive the VM while an error dialog is displayed.
    Get-Process -Name vmmemWindowsSandbox -ErrorAction SilentlyContinue
}

function Invoke-ComboNativeCommand {
    param([string]$Command, [string[]]$Arguments)
    # Preserve stderr and the raw exit code, without PowerShell 5.1 promoting
    # native stderr to an exception before the cleanup record can be written.
    $ErrorActionPreference = 'Continue'
    try {
        $output = & $Command @Arguments 2>&1
        return [pscustomobject]@{ exit_code = $LASTEXITCODE; output = ($output | Out-String).Trim() }
    } catch { return [pscustomobject]@{ exit_code = $null; output = $_.Exception.Message } }
}

function Get-ComboWsbIds {
    param([string]$Text)
    # Use GUIDs, not localized column names. Keep the complete list output.
    [regex]::Matches($Text, '(?i)(?<![0-9a-f])[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?![0-9a-f])') |
        ForEach-Object { $_.Value.ToLowerInvariant() } | Sort-Object -Unique
}

function Get-ComboSandboxClients {
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    foreach ($p in @(Get-Process -Name WindowsSandbox, WindowsSandboxClient, WindowsSandboxRemoteSession -ErrorAction SilentlyContinue |
        Where-Object { $_.SessionId -eq $session } | Sort-Object Id -Descending)) {
        $start = $null; $captureError = ''
        try { $start = $p.StartTime.ToUniversalTime().ToString('o') }
        catch { $captureError = $_.Exception.Message }
        [pscustomobject]@{ name = $p.ProcessName; pid = $p.Id; start_time_utc = $start; capture_error = $captureError }
    }
}

function New-ComboSandboxControl {
    $control = [pscustomobject]@{
        command = $null; sandbox_id = $null; status = 'wsb-unavailable'; detail = 'wsb.exe unavailable (Get-Command).'
        before_ids = @(); before_list = $null; after_list = $null; clients = @()
    }
    $command = Get-Command -Name wsb.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($null -eq $command) { return $control }
    $control.command = $command.Path
    $control.before_list = Invoke-ComboNativeCommand -Command $control.command -Arguments @('list')
    if ($control.before_list.exit_code -ne 0 -or $null -eq $control.before_list.exit_code) {
        $control.status = 'id-unavailable'; $control.detail = 'wsb list before launch failed; cannot attribute a Sandbox ID.'
    } else {
        $control.before_ids = @(Get-ComboWsbIds $control.before_list.output)
        $control.status = 'awaiting-guest'; $control.detail = 'Guest logon.txt not observed; Sandbox ownership unconfirmed.'
    }
    return $control
}

function Set-ComboSandboxId {
    param($Control, [string]$GuestMarker)
    # A new ID alone cannot prove ownership: a manual launch may race ours.
    # Query once only after this batch's guest has written to its mapped out.
    if ($Control.status -ne 'awaiting-guest' -or -not (Test-Path -LiteralPath $GuestMarker -PathType Leaf)) { return }
    $Control.after_list = Invoke-ComboNativeCommand -Command $Control.command -Arguments @('list')
    $Control.status = 'id-unavailable'
    if ($Control.after_list.exit_code -ne 0 -or $null -eq $Control.after_list.exit_code) {
        $Control.detail = 'wsb list after guest logon.txt failed; Sandbox ownership unconfirmed.'
        return
    }
    $ids = @(Get-ComboWsbIds $Control.after_list.output | Where-Object { $Control.before_ids -notcontains $_ })
    if ($ids.Count -ne 1) { $Control.detail = "wsb list did not identify exactly one new Sandbox ID (found $($ids.Count)); no VM stop attempted."; return }
    $Control.clients = @(Get-ComboSandboxClients)
    $Control.sandbox_id = $ids[0]; $Control.status = 'ready'; $Control.detail = 'Captured one new Sandbox ID after this guest wrote logon.txt.'
}

function Stop-ComboSandbox {
    param($Control)
    # VM termination has one method: wsb stop, at most once, for the recorded ID.
    # Client taskkill below only closes windows/dialogs, never claims to stop a VM.
    $stop = [pscustomobject]@{
        name = 'Sandbox VM'; pid = $null; method = 'wsb stop --id'; exit_code = $null
        status = $Control.status; output = $Control.detail; control = $Control
    }
    if ($Control.status -ne 'ready') {
        $stop.output += '; ownership unconfirmed: neither wsb stop nor client taskkill attempted.'
        $stop
        return
    }
    if ($Control.status -eq 'ready') {
        $stop.method = "wsb stop --id $($Control.sandbox_id)"
        $result = Invoke-ComboNativeCommand -Command $Control.command -Arguments @('stop', '--id', $Control.sandbox_id)
        $stop.exit_code = $result.exit_code; $stop.output = $result.output
        $stop.status = if ($null -ne $result.exit_code -and $result.exit_code -eq 0) { 'stop-requested' } else { 'stop-failed' }
    }
    $stop
    foreach ($client in @(Get-ComboSandboxClients)) {
        $captured = @($Control.clients | Where-Object { $_.pid -eq $client.pid })
        if (-not $client.start_time_utc -or $captured.Count -ne 1 -or
            -not $captured[0].start_time_utc -or $captured[0].start_time_utc -cne $client.start_time_utc) {
            $expectedStart = ($captured | ForEach-Object { $_.start_time_utc }) -join ','
            $why = if (-not $captured.Count) { 'not captured at ownership confirmation' } else { 'StartTime mismatch or unavailable' }
            [pscustomobject]@{
                name = $client.name; pid = $client.pid; start_time_utc = $client.start_time_utc
                method = 'taskkill /PID /F (skipped)'; exit_code = $null; status = 'client-skipped'
                output = "Client left open: $why; captured StartTime=$expectedStart; current StartTime=$($client.start_time_utc); $($client.capture_error)"
            }
            continue
        }
        # No /T: descendants may belong to a subsequently opened Sandbox.
        $result = Invoke-ComboNativeCommand -Command taskkill.exe -Arguments @('/PID', [string]$client.pid, '/F')
        [pscustomobject]@{ name = $client.name; pid = $client.pid; start_time_utc = $client.start_time_utc; method = 'taskkill /PID /F'; exit_code = $result.exit_code; status = 'client-cleanup'; output = $result.output }
    }
}

function Export-ComboHostEvents {
    param([string]$Path, [datetime]$Started, [datetime]$Ended)
    $filters = @(
        @{ LogName = 'Application'; Level = 1, 2, 3; StartTime = $Started; EndTime = $Ended },
        @{ LogName = 'System'; Level = 1, 2, 3; StartTime = $Started; EndTime = $Ended },
        @{ LogName = 'Application'; ProviderName = 'Windows Error Reporting'; Id = 1001; StartTime = $Started; EndTime = $Ended }
    )
    $guestCrash = $false
    Set-Content -LiteralPath $Path -Value 'Host event collection (read only)' -Encoding UTF8
    foreach ($filter in $filters) {
        Add-Content -LiteralPath $Path -Value ("===== {0}" -f $filter.LogName) -Encoding UTF8
        $eventErrors = @()
        $events = @(Get-WinEvent -FilterHashtable $filter -ErrorAction SilentlyContinue -ErrorVariable eventErrors)
        foreach ($e in @($events | Sort-Object TimeCreated)) {
            if ($e.Id -eq 1001 -and $e.Message -like '*ContainerCrashDump*') { $guestCrash = $true }
            Add-Content -LiteralPath $Path -Value ("{0:o} {1} id={2} {3}: {4}" -f $e.TimeCreated, $e.LevelDisplayName, $e.Id, $e.ProviderName, (($e.Message | Out-String) -replace '\s+', ' ').Trim()) -Encoding UTF8
        }
        foreach ($e in $eventErrors) { Add-Content -LiteralPath $Path -Value ("event query: {0}" -f $e.Exception.Message) -Encoding UTF8 }
    }
    return $guestCrash
}

function Write-ComboSummary {
    param([string]$OutputDir, [string]$State, [object[]]$Trials = @(), $Kit = $null, [string]$Machine = '',
        [string]$StartedUtc, [string]$EndedUtc, [string[]]$Reasons = @())
    $summary = [pscustomobject][ordered]@{
        schema = 1; batch_state = $State; started_utc = $StartedUtc; ended_utc = $EndedUtc
        vgpu = 'Disable'; kit = $Kit; machine = $Machine; trials = @($Trials); reasons = @($Reasons)
    }
    Write-ComboJson (Join-Path $OutputDir 'summary.json') $summary
    return $summary
}

function Write-ComboReport {
    param([string]$ResultDir, [string]$State, [string]$StartedUtc, [string]$EndedUtc, $Kit = $null,
        [string[]]$Reasons = @(), [object[]]$Cleanup = @(), [bool]$GuestKernelCrash = $false)
    $guest = $null
    $summaryPath = Join-Path $ResultDir 'summary.json'
    if (Test-Path -LiteralPath $summaryPath) {
        try {
            $guest = Get-Content -LiteralPath $summaryPath -Raw -Encoding UTF8 | ConvertFrom-Json
            if ($guest.schema -ne 1 -or $null -eq $guest.trials -or $null -eq $guest.machine -or
                $null -eq $guest.reasons -or -not $guest.batch_state) { throw 'Invalid guest summary schema.' }
        } catch { $Reasons += "Guest summary unreadable: $($_.Exception.Message) (raw output retained in guest/)"; $guest = $null }
    }
    $trials = @(); $machine = ''; $runnerState = $null
    if ($null -ne $guest) {
        $trials = @($guest.trials); $machine = $guest.machine; $runnerState = $guest.batch_state
        $Reasons += @($guest.reasons)
    }
    elseif (Test-Path -LiteralPath (Join-Path $ResultDir 'guest\machine.txt')) {
        $machine = Get-Content -LiteralPath (Join-Path $ResultDir 'guest\machine.txt') -Encoding UTF8 -Raw
    }
    $summary = Write-ComboSummary -OutputDir $ResultDir -State $State -Trials $trials -Kit $Kit -Machine $machine -StartedUtc $StartedUtc -EndedUtc $EndedUtc -Reasons $Reasons
    $summary | Add-Member -NotePropertyName runner_batch_state -NotePropertyValue $runnerState
    $summary | Add-Member -NotePropertyName cleanup -NotePropertyValue @($Cleanup)
    $summary | Add-Member -NotePropertyName guest_kernel_crash -NotePropertyValue $GuestKernelCrash
    Write-ComboJson $summaryPath $summary
    $lines = @("mIV nightly S1; vGPU=Disable", "Start: $StartedUtc", "End: $EndedUtc", "Batch: $State", "Runner: $runnerState")
    if ($null -ne $Kit) { $lines += "Kit source: $($Kit.source_commit); created: $($Kit.created_utc)"; $lines += "Build: $($Kit.build.source_head); core SHA256: $($Kit.build.core_sha256)" }
    if ($State -eq 'sandbox-gone') { $lines += 'SANDBOX GONE without done.txt' }
    if ($GuestKernelCrash) { $lines += 'GUEST KERNEL CRASH (WER ContainerCrashDump); not an mIV process crash' }
    $lines += @($Reasons | ForEach-Object { "Reason: $_" })
    foreach ($trial in $trials) { $lines += "Trial $($trial.name): $($trial.verdict); $(@($trial.reasons) -join '; '); evidence=$($trial.artifacts)" }
    foreach ($entry in $Cleanup) { $lines += "Cleanup: $($entry.name) pid=$($entry.pid) exit=$($entry.exit_code) status=$($entry.status) method=$($entry.method); $($entry.output -replace '\s+', ' ')" }
    $lines += "Artifacts: $ResultDir (summary.json, host-events.txt; guest/runner.txt, guest/heartbeat.txt, guest/trials/ data/evidence/dumps)"
    [IO.File]::WriteAllLines((Join-Path $ResultDir 'report.txt'), [string[]]$lines, (New-Object Text.UTF8Encoding($false)))
    return $summary
}
