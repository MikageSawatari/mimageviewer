# Test-only host orchestration harness. All process/event/time operations are fakes.
[CmdletBinding()]
param([Parameter(Mandatory = $true)][string]$Case,
    [Parameter(Mandatory = $true)][string]$HostScript,
    [Parameter(Mandatory = $true)][string]$Root)
$ErrorActionPreference = 'Stop'
$global:comboFakeStarted = $false; $global:comboFakeCleaned = $false; $global:comboFakeVmChecks = 0
$global:comboFakeNow = [datetime]'2026-11-08T03:00:00'
if ($Case -eq 'outside-window') { $global:comboFakeNow = [datetime]'2026-11-08T12:00:00' }
function Get-Date { if ($global:comboFakeStarted -and $Case -eq 'batch-timeout') { return $global:comboFakeNow.AddMinutes(31) }; return $global:comboFakeNow }
function Start-Sleep { param($Seconds) }
function Trace([string]$Value) { Add-Content -LiteralPath (Join-Path $Root 'fake-calls.txt') -Value $Value -Encoding ASCII }
function Get-Process {
    [CmdletBinding()]
    param([string[]]$Name)
    if ($Name -contains 'vmmemWindowsSandbox') {
        $alive = $Case -eq 'sandbox-busy'
        if ($global:comboFakeStarted -and -not $global:comboFakeCleaned) {
            if ($Case -eq 'batch-timeout') { $alive = $true }
            elseif ($Case -eq 'sandbox-gone') { $global:comboFakeVmChecks++; $alive = $global:comboFakeVmChecks -eq 1 }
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
    $global:comboFakeCleaned = $true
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
