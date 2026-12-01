# Script-only checks: AST, fake package files and a fake build script.
# Never runs Cargo, product executables, process-stop commands or network calls.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path

function Assert-True {
    param([bool] $Condition, [string] $Message)
    if (-not $Condition) { throw "[portable-debug-test] $Message" }
}
function Read-TestAst {
    param([string] $Name)
    $path = Join-Path $PSScriptRoot $Name
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$errors)
    Assert-True ($errors.Count -eq 0) "parse failed: $Name"
    Assert-True ((Get-Content -LiteralPath $path -Raw -Encoding UTF8) -notmatch '[^\x00-\x7f]') "non-ASCII script: $Name"
    return $ast
}
function Import-TestFunction {
    param($Ast, [string] $Name)
    $found = @($Ast.FindAll({ param($n)
        $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -ceq $Name
    }, $true))
    Assert-True ($found.Count -eq 1) "missing function: $Name"
    Set-Item -Path "Function:script:$Name" -Value $found[0].Body.GetScriptBlock()
}
function Assert-Rejected {
    param([scriptblock] $Action, [string] $Message)
    $failed = $false
    try { & $Action } catch { $failed = $true }
    Assert-True $failed $Message
}

$buildAst = Read-TestAst 'build-portable.ps1'
$prepareAst = Read-TestAst 'prepare-portable-smoke.ps1'
$guardAst = Read-TestAst 'build-output-safety.ps1'
Import-TestFunction $guardAst 'Assert-MivFixedCargoOutput'
foreach ($name in @('Write-SmokeBuildManifest', 'Assert-SmokeBuildManifest')) {
    Import-TestFunction $buildAst $name
}
$cargoBuilds = @($buildAst.FindAll({ param($n)
    $n -is [Management.Automation.Language.CommandAst] -and $n.GetCommandName() -eq 'cargo' -and
        $n.CommandElements[1].Extent.Text -eq 'build'
}, $true))
Assert-True ($cargoBuilds.Count -eq 6) 'expected all six portable Rust binary builds'
foreach ($command in $cargoBuilds) {
    Assert-True ($command.Extent.Text.Contains('@assertionArgs')) 'a Rust binary build omitted the debug assertion override'
    Assert-True ($command.Extent.Text.Contains('--target-dir $portableTargetDir')) 'a Rust binary build omitted output isolation'
}
$assertionAssignments = @($buildAst.FindAll({ param($n)
    $n -is [Management.Automation.Language.AssignmentStatementAst] -and $n.Left.Extent.Text -eq '$assertionArgs'
}, $true))
Assert-True ($assertionAssignments.Count -eq 1) 'ambiguous assertion build flags'
$DebugAssertions = $true
Invoke-Expression $assertionAssignments[0].Extent.Text
Assert-True (($assertionArgs -join '|') -ceq '--config|profile.release.debug-assertions=true') 'debug assertion Cargo configuration is wrong'
$DebugAssertions = $false
Invoke-Expression $assertionAssignments[0].Extent.Text
Assert-True ($assertionArgs.Count -eq 0) 'normal release gained assertion overrides'

# The build identity validation must happen on -SkipBuild, before package copy.
$buildText = $buildAst.Extent.Text
Assert-True ($buildText.Contains('if ($SkipBuild) {' + "`r`n" + '        Assert-SmokeBuildManifest $smokeBuildManifest')) 'debug -SkipBuild bypasses build identity validation'
Assert-True ($buildText.IndexOf('Assert-SmokeBuildManifest $smokeBuildManifest') -lt $buildText.IndexOf('$effetuneStage =')) 'build identity validation follows package assembly'

$testRoot = Join-Path $repoRoot ('target\portable-debug-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $testRoot
try {
    # Exercise fixed-output validation against inert metadata, never Cargo.
    function cargo {
        $script:metadataArguments = @($args)
        $global:LASTEXITCODE = 0
        @{ target_directory = $script:metadataTarget; build_directory = $script:metadataBuild } | ConvertTo-Json -Compress
    }
    $savedBuildTarget = [Environment]::GetEnvironmentVariable('CARGO_BUILD_TARGET', 'Process')
    [Environment]::SetEnvironmentVariable('CARGO_BUILD_TARGET', $null, 'Process')
    try {
        foreach ($testScript in @($false, $true)) {
            foreach ($assertions in @($false, $true)) {
                $targetName = if ($testScript) { 'target-portable-test-script' } else { 'target-portable' }
                if ($assertions) { $targetName += '-debug-assertions' }
                $script:metadataTarget = Join-Path $repoRoot $targetName
                $script:metadataBuild = $script:metadataTarget
                Assert-MivFixedCargoOutput -WorkingDirectory $repoRoot -Portable -SmokeTestScript:$testScript -DebugAssertions:$assertions
                $config = ($script:metadataArguments[-1] -replace '\\"', '"')
                Assert-True ($config -ceq ('build.target-dir="' + $script:metadataTarget.Replace('\', '/') + '"')) 'metadata used another flavor build cache'
                $script:metadataBuild = Join-Path $repoRoot 'wrong-cache'
                Assert-Rejected { Assert-MivFixedCargoOutput -WorkingDirectory $repoRoot -Portable -SmokeTestScript:$testScript -DebugAssertions:$assertions } 'shared intermediate build cache accepted'
            }
        }
    }
    finally {
        [Environment]::SetEnvironmentVariable('CARGO_BUILD_TARGET', $savedBuildTarget, 'Process')
        Remove-Item Function:cargo
    }
    # Only HEAD is read by the real function; mock it to keep fixtures standalone.
    function git { $global:LASTEXITCODE = 0; 'fixture-head' }
    $files = @(1..6 | ForEach-Object {
        $path = Join-Path $testRoot ("artifact-$_.exe")
        [IO.File]::WriteAllText($path, "artifact-$_")
        $path
    })
    $manifestPath = Join-Path $testRoot 'build.json'
    $arguments = @{
        Path = $manifestPath; CorePath = $files[0]; RemotePath = $files[1]
        EpubWorkerPath = $files[2]; McpPath = $files[3]; MusicvideoPath = $files[4]
        BrowserHostPath = $files[5]
    }
    foreach ($testScript in @($false, $true)) {
        Write-SmokeBuildManifest @arguments -SourceFingerprint 'source' -TestScript $testScript -DebugAssertions
        Assert-SmokeBuildManifest @arguments -ExpectedSourceFingerprint 'source' -TestScript $testScript -DebugAssertions
        Assert-Rejected { Assert-SmokeBuildManifest @arguments -ExpectedSourceFingerprint 'source' -TestScript $testScript } 'assertion artifacts accepted as release artifacts'
        Assert-Rejected { Assert-SmokeBuildManifest @arguments -ExpectedSourceFingerprint 'other-source' -TestScript $testScript -DebugAssertions } 'stale assertion build accepted'
        Assert-Rejected { Assert-SmokeBuildManifest @arguments -ExpectedSourceFingerprint 'source' -TestScript (-not $testScript) -DebugAssertions } 'wrong test-script features accepted'
        $originalManifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8
        foreach ($badValue in @($false, 'true', $null)) {
            $bad = $originalManifest | ConvertFrom-Json
            $bad.debug_assertions = $badValue
            $bad | ConvertTo-Json | Set-Content -LiteralPath $manifestPath -Encoding ASCII
            Assert-Rejected { Assert-SmokeBuildManifest @arguments -ExpectedSourceFingerprint 'source' -TestScript $testScript -DebugAssertions } 'unproven assertion setting accepted'
        }
        [IO.File]::WriteAllText($manifestPath, $originalManifest)
        foreach ($file in $files) {
            $original = [IO.File]::ReadAllText($file)
            [IO.File]::WriteAllText($file, 'replaced with ordinary build')
            Assert-Rejected { Assert-SmokeBuildManifest @arguments -ExpectedSourceFingerprint 'source' -TestScript $testScript -DebugAssertions } 'changed executable accepted'
            [IO.File]::WriteAllText($file, $original)
        }
        Write-SmokeBuildManifest @arguments -SourceFingerprint 'source' -TestScript $testScript
        Assert-Rejected { Assert-SmokeBuildManifest @arguments -ExpectedSourceFingerprint 'source' -TestScript $testScript -DebugAssertions } 'ordinary release artifact accepted for assertion smoke'
    }
    # Legacy test-script callers and release-check kit readers keep schema v1.
    Write-SmokeBuildManifest @arguments -SourceFingerprint 'source'
    Assert-SmokeBuildManifest @arguments -ExpectedSourceFingerprint 'source'
    $legacy = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-True ($legacy.artifact_flavor -eq 'portable-test-script' -and $legacy.schema_version -eq 1) 'legacy diagnostic identity changed'
    Assert-True ($null -eq $legacy.PSObject.Properties['debug_assertions']) 'legacy diagnostic manifest shape changed'
    Remove-Item Function:git

    # Run only a copied preparation script; its builder is an inert file fixture.
    $fakeRepo = Join-Path $testRoot 'repo'
    $fakeScripts = Join-Path $fakeRepo 'scripts'
    $null = New-Item -ItemType Directory -Path $fakeScripts
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'prepare-portable-smoke.ps1') -Destination $fakeScripts
    [IO.File]::WriteAllText((Join-Path $fakeScripts 'build-portable.ps1'), @'
param([switch]$SkipBuild, [switch]$SmokeTestScript, [switch]$DebugAssertions)
$root = Split-Path $PSScriptRoot -Parent
$name = if ($DebugAssertions) {
    if ($SmokeTestScript) { 'portable-smoke-test-script-debug-assertions' } else { 'portable-smoke-debug-assertions' }
} else { 'portable-smoke' }
$package = Join-Path $root ('target\' + $name + '-package')
$null = New-Item -ItemType Directory -Path (Join-Path $package 'data') -Force
[IO.File]::WriteAllText((Join-Path $package 'mimageviewer.exe'), 'inert fixture')
[IO.File]::WriteAllText((Join-Path $package 'data\real-settings.db'), 'never copy this')
$manifestName = if ($DebugAssertions) { '.debug-assertions-build.json' } else { '.test-script-build.json' }
[IO.File]::WriteAllText((Join-Path $package $manifestName), 'inert manifest')
Add-Content -LiteralPath (Join-Path $root 'build-calls.txt') -Value "$SkipBuild|$SmokeTestScript|$DebugAssertions" -Encoding ASCII
$global:LASTEXITCODE = 0
'@)
    $normalSmoke = Join-Path $fakeRepo 'target\portable-smoke'
    $null = New-Item -ItemType Directory -Path $normalSmoke
    $sentinel = Join-Path $normalSmoke 'keep.txt'
    [IO.File]::WriteAllText($sentinel, 'ordinary release smoke')
    $prepare = Join-Path $fakeScripts 'prepare-portable-smoke.ps1'
    foreach ($testScript in @($false, $true)) {
        $name = if ($testScript) { 'portable-smoke-test-script-debug-assertions' } else { 'portable-smoke-debug-assertions' }
        $expected = Join-Path $fakeRepo ('target\' + $name + '\mimageviewer.exe')
        $actual = @(& $prepare -DebugAssertions -TestScript:$testScript -SkipBuild)
        Assert-True ($actual[-1] -eq $expected) 'debug smoke used a nonisolated executable path'
        Assert-True (Test-Path -LiteralPath $sentinel) 'debug preparation replaced normal smoke'
        $data = Join-Path (Split-Path $expected -Parent) 'data'
        $children = @(Get-ChildItem -LiteralPath $data -Force)
        Assert-True ($children.Count -eq 1 -and $children[0].Name -eq '.disposable-smoke-data') 'source data was copied into smoke'
        Assert-True ((Get-Content -LiteralPath $children[0].FullName -Raw) -match ';debug-assertions=true') 'debug data marker missing'
    }
    $callsPath = Join-Path $fakeRepo 'build-calls.txt'
    $calls = @(Get-Content -LiteralPath $callsPath)
    Assert-True (($calls -join ',') -eq 'True|False|True,True|True|True') 'debug -SkipBuild did not reach the validating builder'
    Assert-Rejected { & $prepare -FromKit -DebugAssertions -TestScript } 'kit assertion mismatch accepted'
    Assert-True (@(Get-Content -LiteralPath $callsPath).Count -eq 2) 'kit mismatch invoked a build before rejecting'

    # Existing ordinary and test-script release preparation keep their paths.
    [IO.File]::WriteAllText((Join-Path $fakeRepo 'Cargo.toml'), "[package]`nversion = `"1.2.3`"`n")
    $ordinaryPackage = Join-Path $fakeRepo 'dist\mImageViewer_portable_v1.2.3'
    $null = New-Item -ItemType Directory -Path $ordinaryPackage
    [IO.File]::WriteAllText((Join-Path $ordinaryPackage 'mimageviewer.exe'), 'ordinary release')
    $ordinary = @(& $prepare -SkipBuild)
    Assert-True ($ordinary[-1] -eq (Join-Path $normalSmoke 'mimageviewer.exe')) 'ordinary smoke path changed'
    Assert-True (@(Get-Content -LiteralPath $callsPath).Count -eq 2) 'ordinary -SkipBuild unexpectedly invoked builder'
    $legacySmoke = @(& $prepare -TestScript -SkipBuild)
    Assert-True ($legacySmoke[-1] -eq (Join-Path $normalSmoke 'mimageviewer.exe')) 'test-script release smoke path changed'
    $legacyMarker = Get-Content -LiteralPath (Join-Path $normalSmoke 'data\.disposable-smoke-data') -Raw
    Assert-True ($legacyMarker.Trim() -ceq 'mimageviewer-disposable-smoke-v1;test-script=true') 'test-script release marker changed'
    [IO.File]::WriteAllText((Join-Path $fakeRepo 'release-check-kit.json'), '{}')
    $kitSmoke = @(& $prepare -TestScript -FromKit -SkipBuild)
    Assert-True ($kitSmoke[-1] -eq (Join-Path $normalSmoke 'mimageviewer.exe')) 'kit release smoke path changed'
    Assert-True (@(Get-Content -LiteralPath $callsPath).Count -eq 3) 'kit preparation unexpectedly invoked builder'
}
finally {
    $expectedPrefix = [IO.Path]::GetFullPath((Join-Path $repoRoot 'target')) + '\'
    Assert-True ([IO.Path]::GetFullPath($testRoot).StartsWith($expectedPrefix, [StringComparison]::OrdinalIgnoreCase)) 'unsafe fixture cleanup path'
    # Preparation already checks the complete fixture subtree for reparse points.
    $null = Import-TestFunction $prepareAst 'Assert-NoReparseTree'
    Assert-NoReparseTree $testRoot 'portable-debug-test-cleanup'
    Remove-Item -LiteralPath $testRoot -Recurse -Force
}
Write-Host '[portable-debug-test] PASS'
