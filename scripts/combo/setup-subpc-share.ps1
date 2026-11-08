# Creates the transfer share for the nightly combination test on the sub PC.
# Run once on the sub PC in an elevated PowerShell (Run as administrator):
#   powershell -NoProfile -ExecutionPolicy Bypass -File \\tsclient\C\home\mimageviewer\scripts\combo\setup-subpc-share.ps1
#
# Layout:
#   C:\miv-combo\drop\     main PC writes the test build and fixture pack here
#   C:\miv-combo\results\  the sub PC writes nightly results here
# Share: \\<sub PC name>\miv-combo, full access for the current user only.
# It does not change firewall rules or the network profile; it only reports them.
# ASCII only on purpose (PowerShell 5.1 reads BOM-less UTF-8 as ANSI).
param(
    [string]$Root = 'C:\miv-combo',
    [string]$ShareName = 'miv-combo'
)
$ErrorActionPreference = 'Stop'

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host 'Run this script in an elevated PowerShell (Run as administrator).'
    exit 1
}

$account = [Security.Principal.WindowsIdentity]::GetCurrent().Name
foreach ($dir in @($Root, (Join-Path $Root 'drop'), (Join-Path $Root 'results'))) {
    if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
    Write-Host ("folder ok: {0}" -f $dir)
}

$existing = Get-SmbShare -Name $ShareName -ErrorAction SilentlyContinue
if ($existing) {
    if ($existing.Path -ne $Root) {
        Write-Host ("share {0} already exists for another path: {1}. Not changed." -f $ShareName, $existing.Path)
        exit 1
    }
    Write-Host ("share {0} already exists for {1}. Not changed." -f $ShareName, $Root)
} else {
    New-SmbShare -Name $ShareName -Path $Root -FullAccess $account | Out-Null
    Write-Host ("created share {0} -> {1}, full access: {2}" -f $ShareName, $Root, $account)
}

Get-SmbShareAccess -Name $ShareName | Format-Table -AutoSize | Out-String | Write-Host
$profiles = Get-NetConnectionProfile | Select-Object InterfaceAlias, NetworkCategory
Write-Host 'network profiles (file sharing needs Private on the LAN):'
$profiles | Format-Table -AutoSize | Out-String | Write-Host
Write-Host ("UNC path for the main PC: \\{0}\{1}" -f $env:COMPUTERNAME, $ShareName)
