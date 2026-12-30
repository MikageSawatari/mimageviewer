# Compares every file of this folder with SHA256SUMS.txt. ASCII only.
$bad = 0; $n = 0
foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot 'SHA256SUMS.txt')) {
    if ($line -notmatch '^([0-9a-f]{64})  (.+)$') { continue }
    $n++; $f = Join-Path $PSScriptRoot $Matches[2]; $want = $Matches[1]
    if (-not (Test-Path -LiteralPath $f) -or (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLower() -ne $want) { $bad++; "BAD $($Matches[2])" }
}
"$n files checked, $bad bad"
if ($bad -or -not $n) { exit 1 }
