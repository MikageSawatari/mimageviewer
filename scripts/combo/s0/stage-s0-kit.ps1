# Main PC: stages the S0 kit for the sub PC at C:\miv-sandbox\s0-kit\in.
# Needs a finished test-script portable package (prepare-portable-smoke.ps1 -TestScript).
# Layout of the kit (mirrors the repository where scripts expect it):
#   in\build\                         target\portable-smoke-package (with .test-script-build.json)
#   in\s0\                            scripts\combo\s0
#   in\scripts\combo\Judge.ps1, in\scripts\panic-log-functions.ps1, in\docs\panic-acknowledged.tsv
#   in\build-repo-root.txt            the repository path compiled into the build (evidence layout)
#   in\combo-kit.marker
# It does not launch anything. ASCII only on purpose.
param([string]$Destination = 'C:\miv-sandbox\s0-kit')
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$package = Join-Path $repo 'target\portable-smoke-package'
$manifestPath = Join-Path $package '.test-script-build.json'
if (-not (Test-Path -LiteralPath $manifestPath)) { throw "no test-script package manifest: $manifestPath" }
$manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
$hash = (Get-FileHash -LiteralPath (Join-Path $package 'mimageviewer.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
if ($hash -ne $manifest.core_sha256) { throw 'package mimageviewer.exe does not match its manifest' }

$in = Join-Path $Destination 'in'
if (Test-Path -LiteralPath $in) { Remove-Item -LiteralPath $in -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $in 'scripts\combo'), (Join-Path $in 'docs') | Out-Null
& robocopy.exe $package (Join-Path $in 'build') /E /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw "robocopy build failed: $LASTEXITCODE" }
& robocopy.exe (Join-Path $repo 'scripts\combo\s0') (Join-Path $in 's0') /E /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw "robocopy s0 failed: $LASTEXITCODE" }
Copy-Item -LiteralPath (Join-Path $repo 'scripts\combo\Judge.ps1') -Destination (Join-Path $in 'scripts\combo\Judge.ps1')
Copy-Item -LiteralPath (Join-Path $repo 'scripts\panic-log-functions.ps1') -Destination (Join-Path $in 'scripts\panic-log-functions.ps1')
Copy-Item -LiteralPath (Join-Path $repo 'docs\panic-acknowledged.tsv') -Destination (Join-Path $in 'docs\panic-acknowledged.tsv')
Set-Content -LiteralPath (Join-Path $in 'build-repo-root.txt') -Value $repo -Encoding ASCII
Set-Content -LiteralPath (Join-Path $in 'combo-kit.marker') -Value ("s0 kit; source_head={0}" -f $manifest.source_head) -Encoding ASCII
Write-Host ("staged {0} (build head {1}, repo root {2})" -f $in, $manifest.source_head, $repo)
