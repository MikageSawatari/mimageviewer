# Fail the release while a recorded crash has not been dispositioned.
#
# panic.log accumulates across sessions and is never rotated at startup, so a
# crash from days ago is still there. It was, and nobody looked: two ownership
# panics sat in it for ten days while the release was prepared.
#
# This script lists every panic record and compares it against the
# dispositions checked in at docs/panic-acknowledged.tsv. Anything not listed
# there fails, so a crash has to be fixed, filed, or explained before shipping.
# It reads only; it never launches the application or writes to its data.
#
# Usage (from the repository root):
#   .\scripts\check-panic-log.ps1              # gate: exit 1 on anything new
#   .\scripts\check-panic-log.ps1 -List        # show every record, exit 0
#   .\scripts\check-panic-log.ps1 -LogDir <p>  # another profile's logs
[CmdletBinding()]
param(
    [string]$LogDir = '',
    [string]$AckFile = '',
    [switch]$List
)

$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrEmpty($AckFile)) {
    # $PSScriptRoot is empty in some hosts (dot-sourcing, -Command, some agents),
    # and a parameter default is bound before the body runs, so resolve it here
    # and fall back to the command path and then the working directory.
    $root = $PSScriptRoot
    if ([string]::IsNullOrEmpty($root) -and -not [string]::IsNullOrEmpty($PSCommandPath)) {
        $root = Split-Path -Parent $PSCommandPath
    }
    if ([string]::IsNullOrEmpty($root)) {
        $AckFile = Join-Path (Get-Location).Path 'docs\panic-acknowledged.tsv'
    } else {
        $AckFile = Join-Path $root '..\docs\panic-acknowledged.tsv'
    }
}
if ([string]::IsNullOrEmpty($LogDir)) {
    $LogDir = Join-Path $env:APPDATA 'mimageviewer\logs\v2'
}

$helperRoot = $PSScriptRoot
if ([string]::IsNullOrEmpty($helperRoot) -and -not [string]::IsNullOrEmpty($PSCommandPath)) {
    $helperRoot = Split-Path -Parent $PSCommandPath
}
if ([string]::IsNullOrEmpty($helperRoot)) {
    $helperRoot = Join-Path (Get-Location).Path 'scripts'
}
. (Join-Path $helperRoot 'panic-log-functions.ps1')

if (-not (Test-Path -LiteralPath $LogDir)) {
    Write-Host "panic log directory not found: $LogDir"
    Write-Host 'Cannot check panic records. Pass -LogDir if the profile lives elsewhere.'
    exit 1
}

$records = Read-PanicRecords -Dir $LogDir
if ($records.Count -eq 0) {
    if (-not (Test-Path -LiteralPath (Join-Path $LogDir 'panic.log')) -and
        -not (Test-Path -LiteralPath (Join-Path $LogDir 'panic.log.bak'))) {
        Write-Host "panic log files are absent in $LogDir (no panic log has been written)"
    } else {
        Write-Host "no panic records in $LogDir"
    }
    exit 0
}

$groups = $records | Group-Object -Property Fingerprint | ForEach-Object {
    $sorted = $_.Group | Sort-Object -Property When
    [pscustomobject]@{
        Fingerprint = $_.Name
        Count       = $_.Count
        First       = $sorted[0].When
        Last        = $sorted[-1].When
        Location    = $sorted[-1].Location
        Payload     = $sorted[-1].Payload
    }
} | Sort-Object -Property Last

if ($List) {
    Write-Host "panic records in ${LogDir}: $($records.Count) in $($groups.Count) distinct kinds"
    foreach ($g in $groups) {
        Write-Host ''
        Write-Host ("  {0}  x{1}" -f $g.Last.ToString('yyyy-MM-dd HH:mm:ss'), $g.Count)
        Write-Host ("    at {0}" -f $g.Location)
        Write-Host ("    {0}" -f $g.Payload)
    }
    exit 0
}

$ack = Read-Acknowledged -Path $AckFile
$new = @($groups | Where-Object { -not $ack.ContainsKey($_.Fingerprint) })

Write-Host "panic records in ${LogDir}: $($records.Count) in $($groups.Count) distinct kinds"
Write-Host "dispositions on file: $($ack.Count) ($AckFile)"

if ($new.Count -eq 0) {
    Write-Host 'OK: every recorded panic has a disposition.'
    exit 0
}

Write-Host ''
Write-Host "UNDISPOSITIONED PANICS: $($new.Count)"
foreach ($g in $new) {
    Write-Host ''
    Write-Host ("  last {0}  x{1}  (first {2})" -f `
        $g.Last.ToString('yyyy-MM-dd HH:mm:ss'), $g.Count, $g.First.ToString('yyyy-MM-dd HH:mm:ss'))
    Write-Host ("    at {0}" -f $g.Location)
    Write-Host ("    {0}" -f $g.Payload)
    Write-Host '    add this line to the disposition file to clear it:'
    Write-Host ("      {0}`t<disposition>`t<note>" -f $g.Fingerprint)
}
Write-Host ''
Write-Host "Fix it, file it, or explain it in $AckFile before shipping."
exit 1
