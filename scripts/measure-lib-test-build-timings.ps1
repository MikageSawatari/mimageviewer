# Measure the lib test build that test-lib-full.ps1 needs (non-test check + test build,
# cold and touch-only incremental) with cargo --timings, validate .config/nextest.toml,
# and time the raw:: tests with LibRaw unoptimized vs opt-level 3 (2026-12-20).
# Each build goes through scripts/measure-test-build.ps1, which samples the commit
# charge and stops cargo near the commit limit (sections 1.908-1.910).
# Run through run-heavy.ps1. Changes no tracked file except the mtime of src/lib.rs.
# ASCII only (Windows PowerShell 5.1).
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string] $LogDir,
    [int] $Jobs = 8,
    [double] $AbortFraction = 0.88,
    # Skip the cold steps 1-2 (for a rerun after an aborted cold build) and finish the test build first.
    [switch] $SkipCold
)
$ErrorActionPreference = 'Continue'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $repo
[void] [IO.Directory]::CreateDirectory($LogDir)
$summary = Join-Path $LogDir 'summary.txt'
function Write-Line([string] $text) { Add-Content -LiteralPath $summary -Value $text; Write-Host $text }
function Get-Slots {
    @(Get-ChildItem 'C:\Users\mikag\AppData\Local\miv-locks' -Directory -Filter 'heavy-slot-*' -ErrorAction SilentlyContinue | ForEach-Object {
            $o = Join-Path $_.FullName 'owner.txt'; if (Test-Path $o) { (Get-Content $o | Select-Object -First 1) } }) -join ' | '
}
function Invoke-Build([string] $label, [string[]] $cargoArgs) {
    $out = Join-Path $LogDir $label
    $started = Get-Date
    Write-Line ('{0} start {1} slots=[{2}]' -f (Get-Date -Format s), $label, (Get-Slots))
    & (Join-Path $repo 'scripts\measure-test-build.ps1') -Label $label -OutDir $out -Jobs $Jobs -AbortFraction $AbortFraction -CargoArgs $cargoArgs
    $s = Join-Path $out 'summary.txt'
    if (Test-Path $s) { Write-Line ((Get-Content $s | Where-Object { $_ -match '^(exit|wall_seconds|commit_|peak_)' }) -join ' ') }
    $timing = Get-ChildItem (Join-Path $repo 'target\cargo-timings') -Filter 'cargo-timing-2*.html' -ErrorAction SilentlyContinue |
        Where-Object { $_.LastWriteTime -ge $started } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($timing) { Copy-Item $timing.FullName (Join-Path $out ($label + '-timing.html')) }
    return (Test-Path $s) -and ((Get-Content $s) -contains 'exit=0')
}
function Invoke-Timed([string] $label, [scriptblock] $body) {
    $w = [Diagnostics.Stopwatch]::StartNew()
    & $body *> (Join-Path $LogDir ($label + '.log'))
    $code = $global:LASTEXITCODE
    Write-Line ('{0} {1} exit={2} seconds={3:F1} slots=[{4}]' -f (Get-Date -Format s), $label, $code, $w.Elapsed.TotalSeconds, (Get-Slots))
}
$check = @('check', '-p', 'mimageviewer', '--lib', '--bins', '--timings')
$build = @('test', '-p', 'mimageviewer', '--lib', '--no-run', '--timings')
$opt = @('--config', 'profile.test.package.libraw-sys.opt-level=3')
$raw = @('-p', 'mimageviewer', '--lib', '--cargo-profile', 'test', '-E', 'test(/^raw::/)', '--no-fail-fast', '--retries', '0')

if ($SkipCold) {
    if (-not (Invoke-Build '2b-test-build-finish' $build)) { Write-Line 'stop: 2b-test-build-finish failed'; exit 1 }
} else {
    if (-not (Invoke-Build '1-check-cold' $check)) { Write-Line 'stop: 1-check-cold failed'; exit 1 }
    if (-not (Invoke-Build '2-test-build-cold' $build)) { Write-Line 'stop: 2-test-build-cold failed'; exit 1 }
}
(Get-Item src\lib.rs).LastWriteTime = Get-Date
[void] (Invoke-Build '3-check-touch' $check)
[void] (Invoke-Build '4-test-build-touch' $build)
Invoke-Timed '5-setup-dlls' { & .\scripts\setup-test-dlls.ps1 -RepoRoot $repo -CargoProfile test }
Invoke-Timed '6-nextest-show-config' { cargo nextest show-config test-groups -p mimageviewer --lib --cargo-profile test }
Invoke-Timed '7-raw-tests-O0' { cargo nextest run @raw }
if (-not (Invoke-Build '8-test-build-libraw-O3' ($build + $opt))) { Write-Line 'stop: 8 failed'; exit 1 }
Invoke-Timed '9-raw-tests-O3' { cargo nextest run @raw @opt }
Write-Line ('{0} done' -f (Get-Date -Format s))
