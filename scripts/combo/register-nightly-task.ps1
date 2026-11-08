# Sub PC task setup only. Nothing is registered by staging or tests.
[CmdletBinding()]
param(
    [ValidateSet('Register', 'Unregister', 'Status')][string]$Action = 'Status',
    [string]$TaskName = 'mIV Nightly S1', [string]$Root = 'C:\miv-combo',
    [string]$HostScript = '',
    [string]$WindowStart = '01:00', [string]$WindowEnd = '07:00',
    [ValidateRange(1, 1440)][int]$BatchMinutes = 30,
    [ValidateRange(1, 86400)][int]$CaseTimeoutSeconds = 180
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Nightly.ps1')
try {
    if (-not $HostScript) { $HostScript = Join-Path $PSScriptRoot 'combo-host.ps1' }
    $HostScript = [IO.Path]::GetFullPath($HostScript)
    if ($Action -eq 'Status') {
        Write-Host "Host script: $HostScript"
        $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
        if ($null -eq $task) { Write-Host "Task not registered: $TaskName"; exit 0 }
        $task | Format-List TaskName, State, Actions, Principal, Settings
        Get-ScheduledTaskInfo -TaskName $TaskName | Format-List
        exit 0
    }
    if ($Action -eq 'Unregister') { Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false; exit 0 }
    $Root = [IO.Path]::GetFullPath($Root)
    Assert-ComboNoReparsePath $Root
    Assert-ComboNoReparsePath $HostScript
    if (-not (Test-Path -LiteralPath $HostScript -PathType Leaf)) { throw "Host script missing: $HostScript" }
    foreach ($value in @($Root, $HostScript)) { if ($value.Contains('"')) { throw 'Quotes are not allowed in task paths.' } }
    $triggerTime = [datetime]'2026-01-01T01:05:00'
    $window = Get-ComboWindow -Now $triggerTime -Start $WindowStart -End $WindowEnd -BatchMinutes $BatchMinutes
    if (-not $window.Allowed) { throw 'The fixed 01:05 trigger must fit a full batch plus five minutes for cleanup in the selected window.' }
    $duration = $window.Deadline - $triggerTime
    $account = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $arguments = New-ComboTaskArguments -HostScript $HostScript -Root $Root -WindowStart $WindowStart -WindowEnd $WindowEnd -BatchMinutes $BatchMinutes -CaseTimeoutSeconds $CaseTimeoutSeconds
    $actionObject = New-ScheduledTaskAction -Execute (Join-Path $PSHOME 'powershell.exe') -Argument $arguments
    $trigger = New-ScheduledTaskTrigger -Daily -At '01:05'
    $principal = New-ScheduledTaskPrincipal -UserId $account -LogonType Interactive -RunLevel Limited
    # Do not wake the machine, change its power plan, or replay missed runs.
    $settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit $duration
    Register-ScheduledTask -TaskName $TaskName -Action $actionObject -Trigger $trigger -Principal $principal -Settings $settings -Description 'One disposable Windows Sandbox batch; vGPU Disable; current logged-on user only.' -Force | Out-Null
    Write-Host "Registered $TaskName for $account daily 01:05 (Interactive, IgnoreNew)."
} catch {
    if ($_.Exception -is [UnauthorizedAccessException] -or $_.Exception.HResult -eq -2147024891 -or
        $_.CategoryInfo.Category -in @('PermissionDenied', 'SecurityError') -or $_.Exception.Message -match '0x80070005|Access is denied') {
        Write-Host 'Task operation requires administrator permission here. Run this command yourself from an elevated PowerShell; no automatic elevation was attempted.'
    }
    Write-Host $_.Exception.Message
    exit 1
}
