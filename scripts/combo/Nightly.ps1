# Function-only S1 support. Windows PowerShell 5.1; ASCII source only.
function Write-ComboJson {
    param([string]$Path, $Value)
    [IO.File]::WriteAllText($Path, ($Value | ConvertTo-Json -Depth 20), (New-Object Text.UTF8Encoding($false)))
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
    $reason = 'ready'
    if (-not $RunNow -and -not $inside) { $reason = 'outside-window' }
    elseif (($finish - $Now).TotalMinutes -lt $BatchMinutes) { $reason = 'insufficient-window' }
    return [pscustomobject]@{ Allowed = ($reason -eq 'ready'); Reason = $reason; Deadline = $finish; Inside = $inside }
}

function New-ComboWsb {
    param([string]$InputDir, [string]$OutputDir, [DateTimeOffset]$DeadlineUtc, [ValidateRange(1, 86400)][int]$CaseTimeoutSeconds = 180)
    $inputXml = [Security.SecurityElement]::Escape([IO.Path]::GetFullPath($InputDir))
    $outputXml = [Security.SecurityElement]::Escape([IO.Path]::GetFullPath($OutputDir))
    $deadline = $DeadlineUtc.UtcDateTime.ToString('o')
    return @"
<Configuration>
  <MappedFolders>
    <MappedFolder><HostFolder>$inputXml</HostFolder><SandboxFolder>C:\Users\WDAGUtilityAccount\Desktop\in</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$outputXml</HostFolder><SandboxFolder>C:\Users\WDAGUtilityAccount\Desktop\out</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
  <Networking>Disable</Networking><ClipboardRedirection>Disable</ClipboardRedirection><vGPU>Disable</vGPU><MemoryInMB>8192</MemoryInMB>
  <LogonCommand><Command>powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\Users\WDAGUtilityAccount\Desktop\in\runner\combo-logon.ps1 -DeadlineUtc $deadline -CaseTimeoutSeconds $CaseTimeoutSeconds</Command></LogonCommand>
</Configuration>
"@
}

function Get-ComboSandboxVm {
    # Window processes can outlive the VM while an error dialog is displayed.
    Get-Process -Name vmmemWindowsSandbox -ErrorAction SilentlyContinue
}

function Stop-ComboSandbox {
    # One cleanup method: taskkill /T /F on Sandbox client PIDs in this session.
    # Do not terminate unrelated Hyper-V processes or another user's session.
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    foreach ($p in @(Get-Process -Name WindowsSandbox, WindowsSandboxClient, WindowsSandboxRemoteSession -ErrorAction SilentlyContinue |
        Where-Object { $_.SessionId -eq $session } | Sort-Object Id -Descending)) {
        $output = & taskkill.exe /PID $p.Id /T /F 2>&1
        [pscustomobject]@{ name = $p.ProcessName; pid = $p.Id; method = 'taskkill /PID /T /F'; exit_code = $LASTEXITCODE; output = ($output | Out-String).Trim() }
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
    foreach ($entry in $Cleanup) { $lines += "Cleanup: $($entry.name) pid=$($entry.pid) exit=$($entry.exit_code) method=$($entry.method)" }
    $lines += "Artifacts: $ResultDir (summary.json, host-events.txt; guest/runner.txt, guest/heartbeat.txt, guest/trials/ data/evidence/dumps)"
    [IO.File]::WriteAllLines((Join-Path $ResultDir 'report.txt'), [string[]]$lines, (New-Object Text.UTF8Encoding($false)))
    return $summary
}
