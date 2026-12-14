# Disposable-file regressions only. Never runs Cargo, product executables or network calls.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
. (Join-Path $PSScriptRoot 'hq-model-test-assets.ps1')

function Assert-True {
    param([bool]$Value, [string]$Message)
    if (-not $Value) { throw $Message }
}
function Assert-Rejected {
    param([scriptblock]$Action, [string]$Expected)
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert-True ($message.Contains($Expected)) "Expected '$Expected', got '$message'"
}

$root = Join-Path $repo ('target\hq-test-assets-' + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$savedAppData = $env:APPDATA
$savedTool = $script:HqTestPreparationTool
$savedLocation = Get-Location
$junction = Join-Path $root 'junction'
try {
    # A synthetic profile path only; no real APPDATA filesystem access.
    $env:APPDATA = Join-Path $root 'synthetic-appdata'
    $bad = Join-Path $env:APPDATA 'mimageviewer\trial'
    $page = Join-Path $PSScriptRoot 'page-turn-smoke.ps1'
    $neverStart = Join-Path $root 'nonexistent-product.exe'
    $ui = Join-Path $PSScriptRoot 'run-upscale-ui-ab.ps1'
    Assert-Rejected { & $page -Exe $neverStart -Setup -DataDir $bad } 'under APPDATA'
    Assert-Rejected { & $page -Exe $neverStart -DataDir $bad } 'under APPDATA'
    Assert-Rejected { & $page -Exe $neverStart -Script 'unused.rhai' -ScriptDataDir $bad } 'under APPDATA'
    Assert-Rejected {
        & $ui -KitPath (Join-Path $root 'kit') -HqAssetsRoot $repo -ResultsPath $bad `
            -EvidenceRepo (Join-Path $root 'evidence') -Observer 'fixture' -EnvironmentNote 'fixture'
    } 'under APPDATA'
    Assert-True (-not (Test-Path -LiteralPath $env:APPDATA)) 'rejected profile destination was created'

    $safe = Join-Path $root 'custom-trial\data'
    $resolved = Assert-MivTestOutputPath -Path 'custom-trial\data' -BasePath $root -Recurse
    Assert-True ($resolved -ceq $safe) 'valid custom test directory changed'
    Assert-True (-not (Test-Path -LiteralPath $safe)) 'validation wrote a destination'

    $real = Join-Path $root 'real-fixture'
    $null = New-Item -ItemType Directory -Path $real
    [IO.File]::WriteAllText((Join-Path $real 'sentinel'), 'unchanged')
    $null = New-Item -ItemType Junction -Path $junction -Target $real
    Assert-Rejected { Assert-MivTestOutputPath -Path (Join-Path $junction 'trial') -BasePath $root } 'reparse point'
    Assert-Rejected { Assert-MivTestOutputPath -Path $root -BasePath $root -Recurse } 'reparse point'
    Assert-Rejected { & $page -Exe $neverStart -Setup -DataDir (Join-Path $junction 'setup') } 'reparse point'
    Assert-Rejected { & $page -Exe $neverStart -DataDir (Join-Path $junction 'measure') } 'reparse point'
    Assert-Rejected {
        & $ui -KitPath (Join-Path $root 'kit') -HqAssetsRoot $repo -ResultsPath (Join-Path $junction 'results') `
            -EvidenceRepo (Join-Path $root 'evidence') -Observer 'fixture' -EnvironmentNote 'fixture'
    } 'reparse point'
    Assert-True (@(Get-ChildItem -LiteralPath $real).Count -eq 1) 'rejected path was written through the junction'
    Assert-True ([IO.File]::ReadAllText((Join-Path $real 'sentinel')) -ceq 'unchanged') 'fixture sentinel changed'

    # Isolate imported Python sources too: a check-only run must not create __pycache__.
    $mini = Join-Path $root 'checker-copy'
    foreach ($relative in @('tools\hq_model\prepare_test_models.py','tools\hq_model\build_hq_addon.py',
        'src\ai\model_catalog.rs','src\hq_model_addon.rs')) {
        $destination = Join-Path $mini $relative
        $null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination)
        Copy-Item -LiteralPath (Join-Path $repo $relative) -Destination $destination
    }
    $script:HqTestPreparationTool = Join-Path $mini 'tools\hq_model\prepare_test_models.py'
    Assert-HqTestModels (Join-Path $repo 'vendor\models')
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $mini 'tools\hq_model\__pycache__'))) 'check-only wrote Python cache'
}
finally {
    $env:APPDATA = $savedAppData
    $script:HqTestPreparationTool = $savedTool
    Set-Location $savedLocation
    $prefix = [IO.Path]::GetFullPath((Join-Path $repo 'target')) + '\'
    Assert-True ([IO.Path]::GetFullPath($root).StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) 'unsafe fixture cleanup'
    # Nonrecursive removal unlinks this fixture junction; never traverse its target.
    if (Test-Path -LiteralPath $junction) { [IO.Directory]::Delete($junction) }
    $null = Assert-MivTestOutputPath -Path $root -BasePath $repo -Recurse
    Remove-Item -LiteralPath $root -Recurse -Force
}
Write-Host '[hq-test-assets] PASS'
