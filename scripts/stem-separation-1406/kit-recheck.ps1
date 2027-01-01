# Checks the rewritten models on this PC: DirectML against the reference, then the CPU against the same reference. ASCII only.
param([string]$Out = 'C:\miv-build\stem-1406b\results', [string[]]$Models = @('kim-fp16-safe-s4', 'small-fp16-plain-s4'), [switch]$SkipCpu, [switch]$IgnoreBusy)
$run = Join-Path $PSScriptRoot 'run-all.ps1'
& $run -Out "$Out\dml" -Models $Models -IgnoreBusy:$IgnoreBusy
if ($LASTEXITCODE -eq 2) { exit 2 }
if (-not $SkipCpu) { & $run -Out "$Out\cpu" -Models kim-fp16-safe-s4 -Provider cpu -ChecksOnly -TimeoutSec 300 -IgnoreBusy }
foreach ($f in Get-ChildItem $Out -Recurse -Filter '*-s4-*.json') {
    $r = Get-Content -Raw $f.FullName | ConvertFrom-Json
    foreach ($part in $r.difference_vs_song_db.PSObject.Properties) {
        $verdict = if ($part.Value -lt -50) { 'OK' } else { 'DIFFERENT' }
        '{0,-22} {1,-4} {2,-7} {3,8} dB  {4}' -f $r.model, $r.provider, $part.Name, $part.Value, $verdict
    }
    if ($r.error) { "$($r.model) $($r.provider) ERROR $($r.error)" }
}
exit 0
