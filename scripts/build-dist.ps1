# mImageViewer distribution build orchestrator (PowerShell).
#
# Runs the full release build as ONE reliable command. The key guarantee: it
# `cargo clean`s the workspace package (release profile) FIRST, so the app code
# is ALWAYS recompiled from current source. This defeats cargo's occasional
# false "up-to-date" for the release build, which has shipped stale binaries
# (see CLAUDE.md "feedback_release_stale_core_cache"). Dependencies stay cached,
# so the clean only costs the app recompile (~4 min core), not a full rebuild.
#
# Process preflight uses the shared build targets, including the workspace-version
# APPDATA runtime. Installed mIV of a different version may keep running.
# Steps:
#   1. complete Rust test gate (scripts\test-full.ps1)
#   2. idle-health analyzer regression tests
#   3. cargo clean release workspace + portable packages (MCP + editor + browser host)
#   4. build-release.ps1   -> launcher + core + remote + EPUB + MCP + editor + browser host
#   5. ISCC                -> installer\Output\mImageViewer_setup.exe
#   6. build-portable.ps1  -> dist\mImageViewer_portable_v<ver>.zip (target-portable)
#   7. inspect the final runtime/portable/installer PE closure
#
# For day-to-day development keep using scripts\build-release.ps1 directly: it is
# the fast incremental build and does NOT clean. This script is only for cutting
# distribution artifacts.
#
# Usage:
#   PS> scripts\build-dist.ps1
#   PS> scripts\build-dist.ps1 -SkipVst3Bridge
#   PS> scripts\build-dist.ps1 -SkipRustTests
#   PS> scripts\build-dist.ps1 -PreserveRuntime
#
# Sub-scripts are launched in a child PowerShell (powershell -File) so their
# `exit` ends only the child and the exit code comes back via $LASTEXITCODE;
# this orchestrator then decides whether to continue.

[CmdletBinding()]
param(
    [switch] $SkipVst3Bridge,
    # Use only when the identical source tree already passed test-full.ps1.
    [switch] $SkipRustTests,
    [switch] $NoSign,
    # Agent-safe mode: never stop mImageViewer processes or modify its APPDATA cache.
    [switch] $PreserveRuntime
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-output-safety.ps1')
Assert-MivFixedCargoOutput
. (Join-Path $PSScriptRoot 'build-process-policy.ps1')
Assert-MivReleaseOutputContract
$repoRoot = (Get-Location).Path
$scripts = Join-Path $repoRoot 'scripts'
$expectedRepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$workspaceTargetDir = Join-Path $repoRoot 'target'
$releaseDir = Join-Path $workspaceTargetDir 'release'
$portableTargetDir = Join-Path $repoRoot 'target-portable'
. (Join-Path $scripts 'effetune-distribution.ps1')
. (Join-Path $scripts 'vst3-host-identity.ps1')
. (Join-Path $scripts 'vlm-worker-identity.ps1')
. (Join-Path $scripts 'musicvideo-build-safety.ps1')
Assert-MivMusicvideoBuildOutputsIdle -OutputPaths @(
    (Join-Path $workspaceTargetDir 'release\mimageviewer-musicvideo.exe'),
    (Join-Path $portableTargetDir 'release\mimageviewer-musicvideo.exe')
)
if ($SkipVst3Bridge) { Assert-MivVst3HostIdentity -RepoRoot $repoRoot }
# Fail before tests/clean if the complete release bundle or tracked licenses are
# missing. build-release stages a fresh copy and signs its PE(s) before embedding.
$null = Assert-MivEffetuneSource -SourceRoot (Join-Path $repoRoot $MivSound.SOURCE_ROOT) `
    -NoticesRoot (Join-Path $repoRoot $MivSound.NOTICES_ROOT)

if ($PreserveRuntime) {
    if (-not $repoRoot.Equals($expectedRepoRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "[build-dist] -PreserveRuntime must be run from the repository root: $expectedRepoRoot"
    }
    $configuredTarget = if ($env:CARGO_TARGET_DIR) {
        $targetCandidate = if ([System.IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) {
            $env:CARGO_TARGET_DIR
        } else {
            Join-Path $repoRoot $env:CARGO_TARGET_DIR
        }
        [System.IO.Path]::GetFullPath($targetCandidate)
    } else {
        [System.IO.Path]::GetFullPath($workspaceTargetDir)
    }
    if (-not $configuredTarget.Equals([System.IO.Path]::GetFullPath((Join-Path $repoRoot 'target')), [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "[build-dist] -PreserveRuntime refuses a Cargo target outside the repository target directory: $configuredTarget"
    }
    foreach ($targetPath in @($workspaceTargetDir, $portableTargetDir)) {
        if (Test-Path -LiteralPath $targetPath) {
            $targetItem = Get-Item -LiteralPath $targetPath -Force
            if (($targetItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "[build-dist] -PreserveRuntime refuses a reparse-point Cargo target: $($targetItem.FullName)"
            }
        }
    }
}

# Code signing is ON by default for distribution builds; pass -NoSign to skip it.
# Assert the signing certificate up front (SimplySign Desktop must be running and
# logged in) so a missing cert fails before the multi-minute clean+build, not
# after. build-release.ps1 / build-portable.ps1 do the actual interleaved signing,
# including EffeTune's .vst3 PE in a staged copy before launcher embeds it.
$sign = -not $NoSign
if ($sign) {
    . (Join-Path $scripts 'sign-files.ps1')
    Assert-MivSignReady
}

# A running mImageViewer holds its own exe open, and `cargo clean` cannot delete a file
# that is open: the clean below fails with "os error 5" and the build stops after the
# multi-minute test gate has already run. build-release.ps1 does stop these, but it runs
# after the clean, so its stopper is no help here. Say so before anything expensive
# starts, and name the processes rather than leaving a bare access-denied to interpret.
# Not stopped automatically from here: this script also runs the test gate, and a viewer
# holding unsaved state is the user's to close.
$exactBuildOutputPaths = @(
    (Join-Path $releaseDir 'mimageviewer.exe'),
    (Join-Path $releaseDir 'mimageviewer-mcp.exe'),
    (Join-Path $releaseDir 'mimageviewer-browser-host.exe'),
    (Join-Path $portableTargetDir 'release\mimageviewer-mcp.exe'),
    (Join-Path $portableTargetDir 'release\mimageviewer-browser-host.exe')
)
# The portable package is replaced too. Read the version before process selection.
$version = Get-MivWorkspaceVersion -RepoRoot $repoRoot
$portableDir = Join-Path $repoRoot "dist\mImageViewer_portable_v$version"
$exactBuildOutputPaths += (Join-Path $portableDir 'mimageviewer.exe')
$exactBuildOutputPaths += (Join-Path $portableDir 'mimageviewer-mcp.exe')
$exactBuildOutputPaths += (Join-Path $portableDir 'mimageviewer-browser-host.exe')
$appDataRoot = Join-Path $env:APPDATA 'mimageviewer'
$runtimeDir = Join-Path $appDataRoot "runtime\$version"
$processSelection = Select-MivBuildProcesses -Snapshot @(Get-MivProcessSnapshot) -RepoRoot $repoRoot `
    -OutputPaths $exactBuildOutputPaths -RuntimeDir $runtimeDir -AppDataRoot $appDataRoot
$running = @($processSelection.Target) + @($processSelection.Undecidable)
if ($running.Count -gt 0) {
    $list = ($running | ForEach-Object { "{0}({1}): {2}" -f $_.Name, $_.ProcessId, $_.Reason }) -join ', '
    $message = "[build-dist] Build-related or undecidable mImageViewer processes are running: $list."
    $message += " Close these processes (including tray instances) and retry before tests/clean."
    $message += " Installed mIV of a different version may keep running."
    throw $message
}

# Run the complete Rust gate before cleaning release outputs. The explicit skip
# exists for retrying packaging/signing on an unchanged, already-tested tree.
. (Join-Path $scripts 'vst3-host-vcrt.ps1')
Assert-MivVst3HostVcrt -RepoRoot $repoRoot
if ($SkipRustTests) {
    Write-Warning '[build-dist] (1/7) Rust test gate skipped; use only for an unchanged tested tree'
} else {
    Write-Host '[build-dist] (1/7) scripts\test-full.ps1'
    $testArgs = @()
    if ($PreserveRuntime) { $testArgs += '-SuppressCrashDialogs' }
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $scripts 'test-full.ps1') @testArgs
    if ($LASTEXITCODE -ne 0) {
        throw ("[build-dist] Rust test gate failed (exit {0})" -f $LASTEXITCODE)
    }
}

# The idle-health smoke is a release gate, so its analyzer tests must be part of
# the distribution path rather than relying on a separate remembered command.
Write-Host "[build-dist] (2/7) python scripts\test_analyze_perf.py"
& python (Join-Path $scripts 'test_analyze_perf.py')
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] idle-health analyzer tests failed (exit {0})" -f $LASTEXITCODE) }
Write-Host '[build-dist]       EffeTune staging/signing-enumeration regression tests'
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $scripts 'test-effetune-distribution.ps1')
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] EffeTune script tests failed (exit {0})" -f $LASTEXITCODE) }
Write-Host '[build-dist]       VST3 host source-identity regression tests'
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $scripts 'test-vst3-host-identity.ps1')
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] VST3 host identity tests failed (exit {0})" -f $LASTEXITCODE) }
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $scripts 'test-vlm-worker-identity.ps1')
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] VLM worker identity tests failed (exit {0})" -f $LASTEXITCODE) }
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $scripts 'test-vst3-host-vcrt.ps1')
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] VST3 host CRT preflight tests failed (exit {0})" -f $LASTEXITCODE) }
foreach ($testScript in @('test-build-dev-safety.ps1', 'test-release-build-safety.ps1', 'test-musicvideo-build-safety.ps1', 'test-build-output-safety.ps1')) {
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $scripts $testScript)
    if ($LASTEXITCODE -ne 0) { throw ("[build-dist] {0} failed (exit {1})" -f $testScript, $LASTEXITCODE) }
}

# --- 1. Clean the workspace package so the app is rebuilt from current source ---
# NOTE: $ErrorActionPreference='Stop' does NOT stop on a native command's non-zero
# exit in PowerShell 5.1, so check $LASTEXITCODE explicitly. A silently-failed
# clean would let the build reuse a stale fingerprint -- the exact bug this script
# exists to prevent.
Write-Host "[build-dist] (3/7) cargo clean --release --target-dir target -p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor -p mimageviewer-browser-host -p mimageviewer-launcher"
& cargo clean --release --target-dir $workspaceTargetDir -p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor -p mimageviewer-browser-host -p mimageviewer-launcher
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] cargo clean (workspace) failed (exit {0})" -f $LASTEXITCODE) }
Write-Host "[build-dist]       cargo clean --release --target-dir target-portable -p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor -p mimageviewer-browser-host"
& cargo clean --release --target-dir $portableTargetDir -p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor -p mimageviewer-browser-host
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] cargo clean (portable) failed (exit {0})" -f $LASTEXITCODE) }

# --- 2. Core + remote + EPUB worker + MCP + editor + browser host + launcher (fresh, since cleaned above) ---
$releaseArgs = @()
if ($SkipVst3Bridge) { $releaseArgs += '-SkipVst3Bridge' }
if ($sign) { $releaseArgs += '-Sign' }
if ($PreserveRuntime) { $releaseArgs += '-PreserveRuntime' }
Write-Host ("[build-dist] (4/7) build-release.ps1 {0}" -f ($releaseArgs -join ' '))
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $scripts 'build-release.ps1') @releaseArgs
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] build-release.ps1 failed (exit {0})" -f $LASTEXITCODE) }

# --- 3. Installer ---
$isccPath = $null
$isccCmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
if ($isccCmd) { $isccPath = $isccCmd.Source }
if (-not $isccPath) {
    foreach ($c in @(
            'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
            'C:\Program Files\Inno Setup 6\ISCC.exe')) {
        if (Test-Path $c) { $isccPath = $c; break }
    }
}
if (-not $isccPath) { throw "[build-dist] ISCC.exe not found. Install Inno Setup 6." }
Write-Host ("[build-dist] (5/7) {0} installer\mimageviewer.iss" -f $isccPath)
& $isccPath (Join-Path $repoRoot 'installer\mimageviewer.iss')
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] ISCC failed (exit {0})" -f $LASTEXITCODE) }

$setupExe = Join-Path $repoRoot 'installer\Output\mImageViewer_setup.exe'
if ($sign) {
    # Sign the installer itself. The launcher inside it was already signed in
    # step 2 (build-release), before Inno embedded it.
    Write-Host ("[build-dist]       signing {0}" -f $setupExe)
    Invoke-MivSign -Files @($setupExe) -Verify
}

# --- 4. Portable (into target-portable; its app package was cleaned above) ---
$portableArgs = @()
if ($sign) { $portableArgs += '-Sign' }
if ($PreserveRuntime) { $portableArgs += '-PreserveRuntime' }
Write-Host "[build-dist] (6/7) build-portable.ps1"
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $scripts 'build-portable.ps1') @portableArgs
if ($LASTEXITCODE -ne 0) { throw ("[build-dist] build-portable.ps1 failed (exit {0})" -f $LASTEXITCODE) }

# The sub-builds inspect their source and staging layouts. Re-run the gate over
# the final loose package and the final installer wrapper before declaring the
# distribution complete. The installer does not load ORT and embeds the launcher,
# so its own directory does not require the app-local companion DLLs.
$finalRuntimePe = @(
    (Join-Path $releaseDir 'mimageviewer.exe'),
    (Join-Path $releaseDir 'mimageviewer-core.exe'),
    (Join-Path $releaseDir 'mimageviewer-remote.exe'),
    (Join-Path $releaseDir 'mimageviewer-epub-pdf.exe'),
    (Join-Path $releaseDir 'mimageviewer-mcp.exe'),
    (Join-Path $releaseDir 'mimageviewer-browser-host.exe'),
    (Join-Path $releaseDir 'mimageviewer-musicvideo.exe'),
    $portableDir,
    (Join-Path $repoRoot ("target/effetune-dist-source/" + $MivSound.BUNDLE_NAME))
)
Write-Host '[build-dist] (7/7) final PE dependency closure'
Assert-MivVst3HostIdentity -RepoRoot $repoRoot
Assert-MivVlmWorkerIdentity -RepoRoot $repoRoot
Assert-MivEffetuneStage -RepoRoot $repoRoot -SourceRoot (Join-Path $repoRoot 'target\effetune-dist-source')
& (Join-Path $scripts 'check-vcrt-pe-dependencies.ps1') `
    -InputPaths $finalRuntimePe -RequireCompanionRuntime `
    -ReportPath 'target\vcrt-pe-reports\dist-runtime-portable.json'
& (Join-Path $scripts 'check-vcrt-pe-dependencies.ps1') `
    -InputPaths $setupExe `
    -ReportPath 'target\vcrt-pe-reports\dist-installer.json'
& (Join-Path $scripts 'check-app-icon-resources.ps1') -InputPaths @(
    (Join-Path $releaseDir 'mimageviewer-core.exe'),
    (Join-Path $releaseDir 'mimageviewer.exe'),
    (Join-Path $portableDir 'mimageviewer.exe')
)

# --- Summary ---
Write-Host ""
Write-Host "[build-dist] DONE. Distribution artifacts:"
Write-Host ("  single exe : {0}" -f (Join-Path $releaseDir 'mimageviewer.exe'))
Write-Host ("  installer  : {0}" -f (Join-Path $repoRoot 'installer\Output\mImageViewer_setup.exe'))
$portableZip = Get-ChildItem (Join-Path $repoRoot 'dist') -Filter 'mImageViewer_portable_v*.zip' -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if ($portableZip) { Write-Host ("  portable   : {0}" -f $portableZip.FullName) }
Write-Host ""
Write-Host "Note: the Vector zip (installer + readme) is a normal-release-only step, not built here."
exit 0
