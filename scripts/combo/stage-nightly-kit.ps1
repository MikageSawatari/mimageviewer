# Main PC only: creates a new self-contained kit; launches no product or VM.
[CmdletBinding()]
param(
    [string]$Destination = 'C:\miv-sandbox\nightly-kit',
    [string]$Package = '',
    [string]$BuildRepoRoot = ''
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Nightly.ps1')
$inputs = Resolve-ComboStageInputs -ScriptRoot $PSScriptRoot -Package $Package -BuildRepoRoot $BuildRepoRoot
$repo = $inputs.repo; $Package = $inputs.package; $BuildRepoRoot = $inputs.build_repo_root
$Destination = [IO.Path]::GetFullPath($Destination)
Assert-ComboNoReparsePath $Destination
if (Test-Path -LiteralPath $Destination) { throw 'Destination already exists. Use a new kit directory; existing kits are never removed.' }
$build = Assert-ComboBuild $Package
$head = (& git -C $repo rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0) { throw 'Cannot read kit source commit.' }
$dirty = @(& git -C $repo status --porcelain -- scripts/combo scripts/ui-smoke/multi-window-stills.rhai scripts/ui-smoke/generate_multi_window_stills_fixture.py scripts/page-turn/generate_fixture.py scripts/panic-log-functions.ps1 docs/panic-acknowledged.tsv)
if ($LASTEXITCODE -ne 0) { throw 'Cannot read kit source status.' }
Copy-ComboTree $Package (Join-Path $Destination 'build')
Copy-ComboTree (Join-Path $PSScriptRoot 'runner') (Join-Path $Destination 'runner')
$support = Join-Path $Destination 'scripts\combo'
$caseDir = Join-Path $Destination 'cases\multi-window-stills'
$null = New-Item -ItemType Directory -Force -Path $support, $caseDir, (Join-Path $Destination 'docs')
foreach ($name in @('Nightly.ps1', 'Judge.ps1', 'combo-host.ps1', 'register-nightly-task.ps1')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $support
}
Copy-Item -LiteralPath (Join-Path $repo 'scripts\panic-log-functions.ps1') -Destination (Join-Path $Destination 'scripts\panic-log-functions.ps1')
Copy-Item -LiteralPath (Join-Path $repo 'docs\panic-acknowledged.tsv') -Destination (Join-Path $Destination 'docs\panic-acknowledged.tsv')
Copy-Item -LiteralPath (Join-Path $repo 'scripts\ui-smoke\multi-window-stills.rhai') -Destination $caseDir
& python (Join-Path $repo 'scripts\ui-smoke\generate_multi_window_stills_fixture.py') (Join-Path $caseDir 'fixture')
if ($LASTEXITCODE -ne 0) { throw "Fixture generation failed: $LASTEXITCODE (incomplete kit retained)" }
$settings = '{"detached_viewer_open_images_in_window":true,"auto_fullscreen_image_folders":true,"default_spread_mode":"LtrCover","default_reading_flow":"Paged","singleton_spread_first_enabled":true,"singleton_spread_last_enabled":true,"sidecar_backup_enabled":true}'
[IO.File]::WriteAllText((Join-Path $caseDir 'settings-override.json'), $settings, (New-Object Text.UTF8Encoding($false)))
[IO.File]::WriteAllText((Join-Path $Destination 'build-repo-root.txt'), [IO.Path]::GetFullPath($BuildRepoRoot), (New-Object Text.UTF8Encoding($false)))
Set-Content -LiteralPath (Join-Path $Destination 'combo-kit.marker') -Value 'miv-combo-nightly-s1' -Encoding ASCII
$null = New-ComboKitManifest -Root $Destination -SourceCommit $head -SourceDirty ($dirty.Count -gt 0)
$kit = Assert-ComboKit $Destination
Write-Host "Staged: $Destination; files=$(@($kit.files).Count); build=$($build.source_head)"
Write-Host "Build repository path: $BuildRepoRoot (must match the path compiled into this package)."
