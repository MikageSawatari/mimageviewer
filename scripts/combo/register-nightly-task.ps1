# Sub PC task setup only. Nothing is registered by staging or tests.
[CmdletBinding()]
param(
    [ValidateSet('Register', 'Unregister', 'Status')][string]$Action = 'Status',
    [string]$TaskName = 'mIV Nightly S1', [string]$Root = 'C:\miv-combo',
    [string]$HostScript = (Join-Path $PSScriptRoot 'combo-host.ps1'),
    [string]$WindowStart = '01:00', [string]$WindowEnd = '07:00',
    [ValidateRange(1, 1440)][int]$BatchMinutes = 30,
    [ValidateRange(1, 86400)][int]$CaseTimeoutSeconds = 180
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Nightly.ps1')
try {
    if ($Action -eq 'Status') {
        $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
        if ($null -eq $task) { Write-Host "Task not registered: $TaskName"; exit 0 }
        $task | Format-List TaskName, State, Actions, Principal, Settings
        Get-ScheduledTaskInfo -TaskName $TaskName | Format-List
        exit 0
    }
    if ($Action -eq 'Unregister') { Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false; exit 0 }
    $Root = [IO.Path]::GetFullPath($Root)
    $HostScript = [IO.Path]::GetFullPath($HostScript)
    Assert-ComboNoReparsePath $Root
    Assert-ComboNoReparsePath $HostScript
    if (-not (Test-Path -LiteralPath $HostScript -PathType Leaf)) { throw "Host script missing: $HostScript" }
    foreach ($value in @($Root, $HostScript)) { if ($value.Contains('"')) { throw 'Quotes are not allowed in task paths.' } }
    $triggerTime = [datetime]'2026-01-01T01:05:00'
    $window = Get-ComboWindow -Now $triggerTime -Start $WindowStart -End $WindowEnd -BatchMinutes $BatchMinutes
    if (-not $window.Allowed) { throw 'The fixed 01:05 trigger must fit in the selected window with a full batch budget.' }
    $duration = $window.Deadline - $triggerTime
    $account = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $arguments = '-NoProfile -ExecutionPolicy Bypass -File "{0}" -Root "{1}" -WindowStart {2} -WindowEnd {3} -BatchMinutes {4} -CaseTimeoutSeconds {5}' -f $HostScript, $Root, $WindowStart, $WindowEnd, $BatchMinutes, $CaseTimeoutSeconds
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
