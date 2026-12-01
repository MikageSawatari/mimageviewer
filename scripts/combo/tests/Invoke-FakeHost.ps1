# Test-only host orchestration harness. All process/event/time operations are fakes.
[CmdletBinding()]
param([Parameter(Mandatory = $true)][string]$Case,
    [Parameter(Mandatory = $true)][string]$HostScript,
    [Parameter(Mandatory = $true)][string]$Root)
$ErrorActionPreference = 'Stop'
$global:comboFakeStarted = $false; $global:comboFakeVmStopped = $false; $global:comboFakeVmChecks = 0
$global:comboFakeScenario = $Case
if ($Case -like 'timeout-*' -or $Case -eq 'ownership-race') { $global:comboFakeScenario = 'batch-timeout' }
$global:comboFakeSandboxId = 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee'
$global:comboFakeNow = [datetime]'2026-11-08T03:00:00'
if ($Case -eq 'outside-window') { $global:comboFakeNow = [datetime]'2026-11-08T12:00:00' }
if ($Case -eq 'budget-insufficient') { $global:comboFakeNow = [datetime]'2026-11-08T01:05:00' }
function Get-Date { return $global:comboFakeNow }
function Start-Sleep {
    param($Seconds)
    Trace "fake-sleep $Seconds"
    $global:comboFakeNow = $global:comboFakeNow.AddSeconds($Seconds)
    if ($Case -eq 'marker-after-vm' -and -not (Test-Path -LiteralPath (Join-Path $global:comboFakeOut 'logon.txt'))) {
        Write-FakeGuestMarker
        Write-FakeDone 'Success'
    }
    if ($Case -in @('guest-deadline-before', 'guest-deadline-after', 'gone-after-deadline') -and -not $global:comboFakeVmStopped) {
        if ($Case -ne 'guest-deadline-before') { $global:comboFakeNow = $global:comboFakeNow.AddSeconds(2) }
        if ($Case -ne 'gone-after-deadline') {
            Add-Content -LiteralPath (Join-Path $global:comboFakeOut 'heartbeat.txt') -Value 'GUEST DEADLINE SHUTDOWN: fake guest self-shutdown' -Encoding ASCII
        }
        $global:comboFakeVmStopped = $true
    }
}
function Trace([string]$Value) { Add-Content -LiteralPath (Join-Path $Root 'fake-calls.txt') -Value $Value -Encoding ASCII }
function Write-FakeGuestMarker {
    Trace 'guest-marker logon.txt'
    Set-Content -LiteralPath (Join-Path $global:comboFakeOut 'logon.txt') -Value 'fake guest logon' -Encoding ASCII
}
function Write-FakeDone([string]$Verdict) {
    $trial = [ordered]@{
        name = '001-multi-window-stills'; verdict = $Verdict; reasons = @("fake $Verdict verdict")
        exit_code = [int]($Verdict -eq 'Failure'); artifacts = 'guest/trials/001-multi-window-stills'
    }
    $summary = [ordered]@{ schema = 1; batch_state = 'completed'; machine = 'OS=fake-host; DPI=96'; trials = @($trial); reasons = @() }
    [IO.File]::WriteAllText((Join-Path $global:comboFakeOut 'summary.json'), ($summary | ConvertTo-Json -Depth 5))
    Set-Content -LiteralPath (Join-Path $global:comboFakeOut 'done.txt') -Value 'completed' -Encoding ASCII
}
function Get-Process {
    [CmdletBinding()]
    param([string[]]$Name)
    if ($Name -contains 'vmmemWindowsSandbox') {
        $alive = $Case -eq 'sandbox-busy'
        if ($global:comboFakeStarted -and -not $global:comboFakeVmStopped) {
            if ($global:comboFakeScenario -eq 'batch-timeout') { $alive = $true }
            elseif ($Case -in @('sandbox-gone', 'no-marker-gone')) { $global:comboFakeVmChecks++; $alive = $global:comboFakeVmChecks -eq 1 }
            else { $alive = $true }
        }
        if ($alive) { [pscustomobject]@{ ProcessName = 'vmmemWindowsSandbox'; Id = 900000 } }
    } elseif ($Name -contains 'WindowsSandboxRemoteSession') {
        if ($global:comboFakeStarted) {
            $start = [datetime]'2026-11-08T02:59:00'
            if ($Case -eq 'reused-client-pid' -and $global:comboFakeVmStopped) { $start = $start.AddMinutes(2) }
            [pscustomobject]@{ ProcessName = 'WindowsSandboxRemoteSession'; Id = 900001; SessionId = [Diagnostics.Process]::GetCurrentProcess().SessionId; StartTime = $start }
            if ($Case -eq 'new-client-after-ownership' -and $global:comboFakeVmStopped) {
                [pscustomobject]@{ ProcessName = 'WindowsSandboxClient'; Id = 900003; SessionId = [Diagnostics.Process]::GetCurrentProcess().SessionId; StartTime = $start.AddMinutes(2) }
            }
        }
    } else { throw "Unexpected fake Get-Process: $Name" }
}
function taskkill.exe {
    Trace "taskkill $args"
    # Client termination deliberately does NOT stop the server-owned VM.
    $global:LASTEXITCODE = 0
    'fake process tree terminated'
}
function Start-Process {
    [CmdletBinding()]
    param([string]$FilePath, [switch]$PassThru)
    if (-not $FilePath.EndsWith('.wsb')) { throw 'Only a fake .wsb launch is allowed in this harness.' }
    Trace "fake-start $FilePath"
    $global:comboFakeStarted = $true
    [xml]$wsb = Get-Content -LiteralPath $FilePath -Raw -Encoding UTF8
    $out = $wsb.Configuration.MappedFolders.MappedFolder[1].HostFolder
    $global:comboFakeOut = $out
    if ($wsb.Configuration.LogonCommand.Command -notmatch '-GuestDeadlineUtc (\S+)') { throw 'Expected a single explicit guest deadline in WSB.' }
    $guestDeadline = ([DateTimeOffset]::Parse($Matches[1])).LocalDateTime
    if ($global:comboFakeScenario -eq 'batch-timeout' -or $Case -in @('guest-deadline-after', 'gone-after-deadline')) { $global:comboFakeNow = $guestDeadline.AddSeconds(58) }
    if ($Case -eq 'guest-deadline-before') { $global:comboFakeNow = $guestDeadline.AddSeconds(-2) }
    if ($Case -in @('ownership-race', 'no-marker-gone')) {
        Trace 'foreign-vm ffffffff-bbbb-cccc-dddd-eeeeeeeeeeee (no guest marker)'
    } else {
        Set-Content -LiteralPath (Join-Path $out 'machine.txt') -Value 'OS=fake-host; DPI=96' -Encoding ASCII
        Set-Content -LiteralPath (Join-Path $out 'heartbeat.txt') -Value 'fake heartbeat' -Encoding ASCII
        if ($Case -ne 'marker-after-vm') { Write-FakeGuestMarker }
    }
    if ($Case -cin @('Success', 'Failure', 'bad-done')) { Write-FakeDone $Case }
    if ($Case -in @('new-client-after-ownership', 'reused-client-pid')) { Write-FakeDone 'Success' }
    [pscustomobject]@{ Id = 900002 }
}
function Get-Command {
    [CmdletBinding()]
    param([string]$Name, [string]$CommandType)
    if ($Name -cne 'wsb.exe' -or $CommandType -cne 'Application') { throw "Unexpected fake Get-Command: $Name" }
    if ($Case -ne 'timeout-no-wsb') { [pscustomobject]@{ Path = 'Invoke-ComboFakeWsb' } }
}
function Invoke-ComboFakeWsb {
    Trace "wsb $args"
    $global:LASTEXITCODE = 0
    if ($args[0] -eq 'list') {
        if ($Case -eq 'timeout-baseline-failed' -and -not $global:comboFakeStarted) { $global:LASTEXITCODE = 8; 'FAKE baseline list failed'; return }
        if ($Case -eq 'timeout-list-failed' -and $global:comboFakeStarted) { $global:LASTEXITCODE = 7; 'FAKE list failed'; return }
        # An older stopped ID must not be mistaken for this batch's VM.
        'ID                                    Status   Uptime'
        '11111111-2222-3333-4444-555555555555    Stopped  0'
        if ($global:comboFakeStarted -and $Case -ne 'timeout-no-id') {
            if ($Case -in @('ownership-race', 'no-marker-gone')) { 'ffffffff-bbbb-cccc-dddd-eeeeeeeeeeee    Running  1' }
            else { "$global:comboFakeSandboxId    Running  1" }
            if ($Case -eq 'timeout-ambiguous-id') { '99999999-8888-7777-6666-555555555555    Running  1' }
        }
    } elseif ($args[0] -eq 'stop' -and $args[1] -eq '--id' -and $args[2] -ceq $global:comboFakeSandboxId) {
        if ($Case -eq 'timeout-stop-failed') { $global:LASTEXITCODE = 9; 'FAKE wsb stop failed'; return }
        $global:comboFakeVmStopped = $true
        'FAKE VM stopped by ID'
    } else { throw "Unexpected fake wsb invocation: $args" }
}
function Get-WinEvent {
    [CmdletBinding()]
    param([hashtable]$FilterHashtable)
    [pscustomobject]@{
        TimeCreated = $global:comboFakeNow; LevelDisplayName = 'Warning'; Id = 1001; ProviderName = 'Windows Error Reporting'
        Message = $(if ($Case -eq 'sandbox-gone') { 'ContainerCrashDump FAKE EVENT' } else { 'FAKE EVENT' })
    }
}
$hostArguments = @{ Root = $Root }
if ($Case -eq 'budget-insufficient') { $hostArguments.BatchMinutes = 354 }
& $HostScript @hostArguments
exit $LASTEXITCODE
