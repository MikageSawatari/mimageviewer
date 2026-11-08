# Test-only host orchestration harness. All process/event/time operations are fakes.
[CmdletBinding()]
param([Parameter(Mandatory = $true)][string]$Case,
    [Parameter(Mandatory = $true)][string]$HostScript,
    [Parameter(Mandatory = $true)][string]$Root)
$ErrorActionPreference = 'Stop'
$global:comboFakeStarted = $false; $global:comboFakeVmStopped = $false; $global:comboFakeVmChecks = 0
$global:comboFakeScenario = $Case
if ($Case -like 'timeout-*') { $global:comboFakeScenario = 'batch-timeout' }
$global:comboFakeSandboxId = 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee'
$global:comboFakeNow = [datetime]'2026-11-08T03:00:00'
if ($Case -eq 'outside-window') { $global:comboFakeNow = [datetime]'2026-11-08T12:00:00' }
function Get-Date { return $global:comboFakeNow }
function Start-Sleep {
    param($Seconds)
    Trace "fake-sleep $Seconds"
    $global:comboFakeNow = $global:comboFakeNow.AddSeconds($Seconds)
}
function Trace([string]$Value) { Add-Content -LiteralPath (Join-Path $Root 'fake-calls.txt') -Value $Value -Encoding ASCII }
function Get-Process {
    [CmdletBinding()]
    param([string[]]$Name)
    if ($Name -contains 'vmmemWindowsSandbox') {
        $alive = $Case -eq 'sandbox-busy'
        if ($global:comboFakeStarted -and -not $global:comboFakeVmStopped) {
            if ($global:comboFakeScenario -eq 'batch-timeout') { $alive = $true }
            elseif ($Case -eq 'sandbox-gone') { $global:comboFakeVmChecks++; $alive = $global:comboFakeVmChecks -eq 1 }
            else { $alive = $true }
        }
        if ($alive) { [pscustomobject]@{ ProcessName = 'vmmemWindowsSandbox'; Id = 900000 } }
    } elseif ($Name -contains 'WindowsSandboxRemoteSession') {
        if ($global:comboFakeStarted) {
            [pscustomobject]@{ ProcessName = 'WindowsSandboxRemoteSession'; Id = 900001; SessionId = [Diagnostics.Process]::GetCurrentProcess().SessionId }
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
    if ($global:comboFakeScenario -eq 'batch-timeout') { $global:comboFakeNow = $global:comboFakeNow.AddMinutes(30).AddSeconds(-2) }
    [xml]$wsb = Get-Content -LiteralPath $FilePath -Raw -Encoding UTF8
    $out = $wsb.Configuration.MappedFolders.MappedFolder[1].HostFolder
    Set-Content -LiteralPath (Join-Path $out 'machine.txt') -Value 'OS=fake-host; DPI=96' -Encoding ASCII
    Set-Content -LiteralPath (Join-Path $out 'heartbeat.txt') -Value 'fake heartbeat' -Encoding ASCII
    if ($Case -cin @('Success', 'Failure', 'bad-done')) {
        $trial = [ordered]@{
            name = '001-multi-window-stills'; verdict = $Case; reasons = @("fake $Case verdict")
            exit_code = [int]($Case -eq 'Failure'); artifacts = 'guest/trials/001-multi-window-stills'
        }
        $summary = [ordered]@{ schema = 1; batch_state = 'completed'; machine = 'OS=fake-host; DPI=96'; trials = @($trial); reasons = @() }
        [IO.File]::WriteAllText((Join-Path $out 'summary.json'), ($summary | ConvertTo-Json -Depth 5))
        Set-Content -LiteralPath (Join-Path $out 'done.txt') -Value 'completed' -Encoding ASCII
    }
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
            "$global:comboFakeSandboxId    Running  1"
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
& $HostScript -Root $Root
exit $LASTEXITCODE
