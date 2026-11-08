# Sandbox LogonCommand. Elevated by Sandbox; never self-elevates.
[CmdletBinding()]
param([Parameter(Mandatory = $true)][DateTimeOffset]$GuestDeadlineUtc,
    [ValidateRange(1, 86400)][int]$CaseTimeoutSeconds = 180)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot '..\scripts\combo\Nightly.ps1')
$safe = $false
try {
    Assert-ComboGuestBoundary -ScriptPath $PSCommandPath -ScriptName 'combo-logon.ps1'
    $safe = $true
    $in = 'C:\Users\WDAGUtilityAccount\Desktop\in'
    $out = 'C:\Users\WDAGUtilityAccount\Desktop\out'
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    Set-Content -LiteralPath (Join-Path $out 'logon.txt') -Encoding UTF8 -Value ("user={0} pid={1} session={2} elevatedAdmin={3}" -f $env:USERNAME, $PID, (Get-Process -Id $PID).SessionId, $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))
    $kit = Assert-ComboKit $in
    $dumps = 'C:\combo-dumps'
    $null = New-Item -ItemType Directory -Path $dumps
    & icacls.exe $dumps /grant '*S-1-5-32-545:(OI)(CI)M' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Dump ACL failed: $LASTEXITCODE" }
    $key = 'HKLM:\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\mimageviewer.exe'
    $null = New-Item -Path $key -Force
    $null = New-ItemProperty -Path $key -Name DumpFolder -PropertyType ExpandString -Value $dumps -Force
    $null = New-ItemProperty -Path $key -Name DumpType -PropertyType DWord -Value 1 -Force
    $null = New-ItemProperty -Path $key -Name DumpCount -PropertyType DWord -Value 10 -Force
    # Start the independent deadline guard BEFORE the runner can block.
    $heartbeat = Join-Path $PSScriptRoot 'combo-heartbeat.ps1'
    $null = Start-Process -FilePath powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-File', $heartbeat, '-GuestDeadlineUtc', $GuestDeadlineUtc.UtcDateTime.ToString('o')) -WindowStyle Hidden -PassThru
    $runner = Join-Path $in 'runner\combo-runner.ps1'
    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Minimized', '-File', $runner,
        '-GuestDeadlineUtc', $GuestDeadlineUtc.UtcDateTime.ToString('o'), '-CaseTimeoutSeconds', $CaseTimeoutSeconds)
    # No explorer/cmd intermediary: the console must not steal the foreground.
    $null = Start-Process -FilePath 'powershell.exe' -ArgumentList $arguments -WindowStyle Minimized -PassThru
} catch {
    Write-Host $_.Exception.Message
    if ($safe) {
        $null = Write-ComboSummary -OutputDir $out -State 'runner-error' -StartedUtc ([DateTimeOffset]::UtcNow.ToString('o')) -EndedUtc ([DateTimeOffset]::UtcNow.ToString('o')) -Reasons @($_.Exception.Message)
        Set-Content -LiteralPath (Join-Path $out 'done.txt') -Value 'runner-error' -Encoding ASCII
        & shutdown.exe /s /t 2 | Out-Null
    }
    exit 1
}
