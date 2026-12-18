# Upload the TensorRT acceleration pack (v3 r2) to GitHub Releases as a draft.
# Equivalent to docs/tensorrt-pack-distribution.md section 6, expressed as PowerShell.
#
# Prerequisites:
#   - dist\trt-pack-v3-r2\ must contain the 23 files produced by
#     `cargo run --release --features dev-tools --bin build_trt_pack`
#   - gh CLI must be on PATH and authenticated as MikageSawatari
#     (run `gh auth status` to check)
#
# Usage (from worktree or repo root):
#   powershell -ExecutionPolicy Bypass -File scripts\upload-trt-pack.ps1
#
# This script creates a DRAFT release. Nothing is published until you flip the
# draft flag. Inspect the contents in the Web UI first, then publish via:
#   gh release edit trt-pack-v3-r2 --repo MikageSawatari/mimageviewer --draft=false --prerelease --latest=false
#
# To roll back (safe while still draft):
#   gh release delete trt-pack-v3-r2 --repo MikageSawatari/mimageviewer --yes --cleanup-tag
#
# IMPORTANT: this file is intentionally ASCII-only. Windows PowerShell 5.1 reads
# .ps1 files as ANSI (CP932 in JP locale) unless they carry a UTF-8 BOM, so
# embedding Japanese strings without a BOM produces mojibake and parse errors.

$ErrorActionPreference = 'Stop'

# Resolve repo root from this script's location.
$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
$RepoRoot = Split-Path -Parent $ScriptDir
Set-Location $RepoRoot

$Tag       = 'trt-pack-v3-r2'
$Repo      = 'MikageSawatari/mimageviewer'
$Title     = 'TensorRT acceleration pack v3 r2'
$NotesFile = 'docs\tensorrt-pack-release-notes.md'
$DistDir   = 'dist\trt-pack-v3-r2'

# 23 assets, listed explicitly so an unrelated file in dist\ cannot leak in.
# Order: manifest -> notices -> 17 DLLs -> engine zip.
# r2 includes all seven standard engines and four NOTICE/LICENSE assets.
$Assets = @(
    'manifest.json',
    'NOTICE-NVIDIA.txt',
    'LICENSE-onnxruntime.txt',
    'NOTICE-models.txt',
    'LICENSE-models.txt',
    'cudart64_12.dll',
    'cublas64_12.dll',
    'cublasLt64_12.dll',
    'cufft64_11.dll',
    'cudnn64_9.dll',
    'cudnn_graph64_9.dll',
    'cudnn_ops64_9.dll',
    'nvJitLink_120_0.dll',
    'nvrtc64_120_0.dll',
    'nvrtc-builtins64_129.dll',
    'nvinfer_10.dll',
    'nvinfer_plugin_10.dll',
    'nvonnxparser_10.dll',
    'onnxruntime.dll',
    'onnxruntime_providers_shared.dll',
    'onnxruntime_providers_cuda.dll',
    'onnxruntime_providers_tensorrt.dll',
    'engines-ampere_plus.zip'
)

if ($Assets.Count -ne 23) { throw 'Expected exactly 23 pack assets' }

& (Join-Path $RepoRoot 'scripts\check-vcrt-pe-dependencies.ps1') `
    -InputPaths $DistDir `
    -ReportPath 'target\vcrt-pe-reports\trt-pack-v3-r2.json'

# --- Pre-flight: every asset exists and is non-empty -----------------------
Write-Host '============================================='
Write-Host " Pre-flight: dist\trt-pack-v3-r2\ verification"
Write-Host '============================================='
$totalBytes = [int64]0
foreach ($name in $Assets) {
    $path = Join-Path $DistDir $name
    if (-not (Test-Path $path)) {
        Write-Error "missing: $path"
        exit 1
    }
    $size = (Get-Item $path).Length
    if ($size -le 0) {
        Write-Error "zero-byte: $path"
        exit 1
    }
    $totalBytes += $size
    Write-Host ("  ok: {0,-40} {1,12:N0} bytes" -f $name, $size)
}
$totalGb = [Math]::Round($totalBytes / 1GB, 2)
Write-Host ''
Write-Host ("  total: {0:N0} bytes ({1} GB)" -f $totalBytes, $totalGb)

if (-not (Test-Path $NotesFile)) {
    Write-Error "release notes file not found: $NotesFile"
    exit 1
}

# --- Pre-flight: gh CLI auth ------------------------------------------------
Write-Host ''
Write-Host '============================================='
Write-Host ' Pre-flight: gh CLI auth'
Write-Host '============================================='
gh auth status
if ($LASTEXITCODE -ne 0) {
    Write-Error 'gh CLI is not authenticated. Run `gh auth login` first.'
    exit 1
}

# --- Pre-flight: tag must not already exist ---------------------------------
# Capture both streams without PowerShell 5.1 NativeCommandError wrapping.
# Fetch all pages (including authenticated drafts); every failure aborts.
$probeInfo = New-Object System.Diagnostics.ProcessStartInfo
$probeInfo.FileName = (Get-Command gh -ErrorAction Stop).Source
$probeInfo.Arguments = "api --paginate repos/$Repo/releases --jq .[]"
$probeInfo.UseShellExecute = $false
$probeInfo.CreateNoWindow = $true
$probeInfo.RedirectStandardOutput = $true
$probeInfo.RedirectStandardError = $true
$probeInfo.StandardOutputEncoding = New-Object System.Text.UTF8Encoding($false)
$probeInfo.StandardErrorEncoding = New-Object System.Text.UTF8Encoding($false)
$probe = New-Object System.Diagnostics.Process
$probe.StartInfo = $probeInfo
try {
    [void]$probe.Start()
    $stdoutTask = $probe.StandardOutput.ReadToEndAsync()
    $stderrTask = $probe.StandardError.ReadToEndAsync()
    $probe.WaitForExit()
    $probeText = $stdoutTask.GetAwaiter().GetResult()
    $probeError = $stderrTask.GetAwaiter().GetResult()
    $probeExit = $probe.ExitCode
}
finally {
    $probe.Dispose()
}
if ($probeExit -ne 0) {
    throw "Release listing failed (exit $probeExit). Aborting. $probeError"
}
# gh --jq .[] emits one compact JSON object per line, across all pages.
$matchingReleases = @()
foreach ($line in ($probeText -split '\r?\n')) {
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    try { $release = ConvertFrom-Json -InputObject $line -ErrorAction Stop }
    catch { throw "Invalid release JSON. Aborting. $_" }
    if ($release.tag_name -isnot [string] -or $release.draft -isnot [bool] -or
        $null -eq $release.id) { throw 'Invalid release fields. Aborting.' }
    if ([string]::Equals($release.tag_name, $Tag, [System.StringComparison]::Ordinal)) {
        $matchingReleases += $release
    }
}
if ($matchingReleases.Count -gt 1) {
    Write-Warning "Multiple releases match $Tag. Inspect their IDs manually; no changes made."
    $matchingReleases | ForEach-Object { Write-Host "  id=$($_.id) draft=$($_.draft)" }
    exit 1
}
if ($matchingReleases.Count -eq 1) {
    $existing = $matchingReleases[0]
    if ($existing.draft) {
        Write-Warning "$Tag already exists as draft id=$($existing.id). Aborting without changes."
    }
    else {
        Write-Warning "$Tag is already published. Aborting without changing it."
    }
    exit 1
}

# --- Upload -----------------------------------------------------------------
Write-Host ''
Write-Host '============================================='
Write-Host " gh release create $Tag (draft)"
Write-Host '============================================='
Write-Host "uploading... ($totalGb GB, expect 5-15 minutes)"

# Pass full paths to gh; safer than relying on relative interpretation.
$AssetPaths = $Assets | ForEach-Object { Join-Path $DistDir $_ }

& gh release create $Tag `
    --repo $Repo `
    --target main `
    --title $Title `
    --notes-file $NotesFile `
    --draft `
    --prerelease `
    --latest=false `
    @AssetPaths

if ($LASTEXITCODE -ne 0) {
    Write-Error "gh release create failed (exit $LASTEXITCODE)"
    exit $LASTEXITCODE
}

# --- Done -------------------------------------------------------------------
Write-Host ''
Write-Host '============================================='
Write-Host ' Done (DRAFT, not yet public)'
Write-Host '============================================='
gh release view $Tag --repo $Repo

Write-Host ''
Write-Host 'Inspect the draft in the Web UI:'
Write-Host "  https://github.com/$Repo/releases"
Write-Host ''
Write-Host 'Publish (CLI):'
Write-Host "  gh release edit $Tag --repo $Repo --draft=false --prerelease --latest=false"
Write-Host ''
Write-Host 'Roll back / start over:'
Write-Host "  gh release delete $Tag --repo $Repo --yes --cleanup-tag"
