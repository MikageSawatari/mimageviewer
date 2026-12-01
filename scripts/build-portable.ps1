# mImageViewer portable (loose-deps) build + package script.
#
# Produces a self-contained portable folder + zip that runs by extracting and
# double-clicking, with NO launcher, NO include_bytes extraction, and NO APPDATA
# usage by mIV and mIV Sound (data goes to <exe_dir>\data). User VSTs may use
# their own nonportable storage. See docs/portable-build-plan.md.
#
# Output:
#   dist\mImageViewer_portable_v<VERSION>\        (loose folder)
#   dist\mImageViewer_portable_v<VERSION>.zip     (distributable)
#
# Usage:
#   PS> scripts\build-portable.ps1
#   PS> scripts\build-portable.ps1 -SkipBuild      (re-assemble only, reuse last core build)
#   PS> scripts\build-portable.ps1 -KeepRunning    (do not stop repo-built app processes)
#   PS> scripts\build-portable.ps1 -SmokeTestScript (diagnostic package; no dist/zip/sign)
#   PS> scripts\build-portable.ps1 -DebugAssertions (isolated diagnostic package)
#   PS> scripts\build-portable.ps1 -PreserveRuntime

[CmdletBinding()]
param(
    [switch] $SkipBuild,
    [switch] $Sign,
    [switch] $KeepRunning,
    [switch] $SmokeTestScript,
    [switch] $DebugAssertions,
    # Never stop mImageViewer processes; fail before build or package replacement.
    [switch] $PreserveRuntime
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-output-safety.ps1')
Assert-MivFixedCargoOutput -WorkingDirectory (Join-Path $PSScriptRoot '..') -Portable -SmokeTestScript:$SmokeTestScript -DebugAssertions:$DebugAssertions
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. (Join-Path $PSScriptRoot 'build-process-policy.ps1')
. (Join-Path $PSScriptRoot 'vlm-worker-identity.ps1')
. (Join-Path $PSScriptRoot 'vst3-host-identity.ps1')
. (Join-Path $PSScriptRoot 'effetune-distribution.ps1')

if (($SmokeTestScript -or $DebugAssertions) -and $Sign) {
    throw '[portable-smoke-build] -Sign is not supported for diagnostic smoke artifacts'
}
if ($KeepRunning -and $PreserveRuntime) {
    throw '[portable] -KeepRunning and -PreserveRuntime have different process contracts and cannot be combined'
}

function Get-NormalizedPath {
    param([string] $Path)
    return [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
}

function Assert-ExactPath {
    param(
        [string] $Path,
        [string] $Expected,
        [string] $Label
    )
    $actualFull = Get-NormalizedPath $Path
    $expectedFull = Get-NormalizedPath $Expected
    if (-not $actualFull.Equals($expectedFull, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "[$Label] refusing unexpected path: $actualFull (expected $expectedFull)"
    }
    return $actualFull
}

function Assert-NoReparseTree {
    param(
        [string] $Path,
        [string] $Label
    )
    if (-not (Test-Path -LiteralPath $Path)) { return }
    $pending = New-Object System.Collections.Stack
    $pending.Push((Get-Item -LiteralPath $Path -Force))
    while ($pending.Count -gt 0) {
        $item = $pending.Pop()
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "[$Label] refusing reparse point: $($item.FullName)"
        }
        if ($item.PSIsContainer) {
            foreach ($child in (Get-ChildItem -LiteralPath $item.FullName -Force)) {
                $pending.Push($child)
            }
        }
    }
}

function Assert-NoReparsePath {
    param(
        [string] $Path,
        [string] $StopAt,
        [string] $Label
    )
    $current = Get-NormalizedPath $Path
    $stop = Get-NormalizedPath $StopAt
    if (-not ($current.Equals($stop, [System.StringComparison]::OrdinalIgnoreCase) -or
        $current.StartsWith(($stop + '\'), [System.StringComparison]::OrdinalIgnoreCase))) {
        throw "[$Label] refusing path outside repository: $current"
    }
    while ($true) {
        if (Test-Path -LiteralPath $current) {
            $item = Get-Item -LiteralPath $current -Force
            if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "[$Label] refusing reparse point: $($item.FullName)"
            }
        }
        if ($current.Equals($stop, [System.StringComparison]::OrdinalIgnoreCase)) { break }
        $parent = Split-Path -Parent $current
        if (-not $parent -or $parent -eq $current) {
            throw "[$Label] could not reach repository root from $Path"
        }
        $current = Get-NormalizedPath $parent
    }
}

function Get-MivOrdinalUniquePaths {
    param([object[]] $Paths)

    [string[]] $sorted = @($Paths | ForEach-Object { [string] $_ })
    [System.Array]::Sort($sorted, [System.StringComparer]::Ordinal)

    $unique = New-Object 'System.Collections.Generic.List[string]'
    $previous = $null
    $hasPrevious = $false
    foreach ($path in $sorted) {
        if (-not $hasPrevious -or -not [System.StringComparer]::Ordinal.Equals($previous, $path)) {
            $unique.Add($path)
            $previous = $path
            $hasPrevious = $true
        }
    }
    return $unique.ToArray()
}

function Get-MivSourceFingerprintRecords {
    param([string] $Root)

    $sourcePaths = @(
        'Cargo.toml',
        'Cargo.lock',
        'build.rs',
        '.cargo',
        'src',
        'crates',
        'assets',
        'vendor/eframe',
        'vendor/egui',
        'vendor/egui-wgpu',
        'vendor/twemoji'
    )
    $relativeFiles = @(& git -C $Root ls-files --cached --others --exclude-standard -- $sourcePaths)
    if ($LASTEXITCODE -ne 0) {
        throw '[portable-smoke-build] failed to enumerate build source files'
    }
    # These build.rs inputs live below ignored vendor roots, so git enumeration
    # cannot see them. Include them explicitly in the source fingerprint.
    $explicitInputs = @(
        (Join-Path $Root 'vendor\ffmpeg\VERSION')
    )
    # The MCP adapter embeds only these manual HTML inputs, including ignored
    # local pages. A help-only edit must invalidate diagnostic -SkipBuild reuse.
    foreach ($manualDir in @('htdocs\mimageviewer\manual', 'htdocs\mimageviewer\manual\sound')) {
        $explicitInputs += @(Get-ChildItem -LiteralPath (Join-Path $Root $manualDir) -Filter '*.html' -File |
            Where-Object { $_.Name -cne 'changelog.html' } | ForEach-Object { $_.FullName })
    }
    $explicitInputs += @(Get-ChildItem -LiteralPath (Join-Path $Root 'vendor\twemoji\svg') -Filter '*.svg' -File -ErrorAction SilentlyContinue |
        ForEach-Object { $_.FullName })
    $explicitInputs += @(Get-ChildItem -LiteralPath (Join-Path $Root 'assets\annotation-stamps') -Filter '*.svg' -File -ErrorAction SilentlyContinue |
        ForEach-Object { $_.FullName })
    foreach ($absoluteInput in $explicitInputs) {
        if (Test-Path -LiteralPath $absoluteInput -PathType Leaf) {
            $relativeFiles += (Get-NormalizedPath $absoluteInput).Substring((Get-NormalizedPath $Root).Length + 1).Replace('\', '/')
        }
    }
    $relativeFiles = @(Get-MivOrdinalUniquePaths $relativeFiles)
    if ($relativeFiles.Count -eq 0) {
        throw '[portable-smoke-build] build source file set is empty'
    }

    return @($relativeFiles | ForEach-Object {
        $relative = $_
        $absolute = Join-Path $Root ($relative -replace '/', '\')
        if (-not (Test-Path -LiteralPath $absolute -PathType Leaf)) {
            throw "[portable-smoke-build] source disappeared while fingerprinting: $relative"
        }
        $hash = (Get-FileHash -LiteralPath $absolute -Algorithm SHA256).Hash.ToLowerInvariant()
        "$relative`t$hash"
    })
}

function Get-MivSourceFingerprint {
    param([string] $Root)

    $records = @(Get-MivSourceFingerprintRecords $Root)
    $bytes = [System.Text.Encoding]::UTF8.GetBytes(($records -join "`n"))
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        return (($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString('x2') }) -join '')
    }
    finally {
        $sha.Dispose()
    }
}

function Write-SmokeBuildManifest {
    param(
        [string] $Path,
        [string] $SourceFingerprint,
        [string] $CorePath,
        [string] $RemotePath,
        [string] $EpubWorkerPath,
        [string] $McpPath,
        [string] $MusicvideoPath,
        [string] $BrowserHostPath,
        [bool] $TestScript = $true,
        [switch] $DebugAssertions
    )
    $head = (& git -C $repoRoot rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $head) {
        throw '[portable-smoke-build] failed to read git HEAD'
    }
    $expectedFeatures = @(if ($TestScript) { 'portable'; 'test-script' } else { 'portable' })
    $expectedFlavor = if ($TestScript) { 'portable-test-script' } else { 'portable' }
    if ($DebugAssertions) { $expectedFlavor += '-debug-assertions' }
    $manifest = [ordered]@{
        schema_version = 1
        artifact_flavor = $expectedFlavor
        cargo_profile = 'release'
        features = $expectedFeatures
        source_head = $head
        source_fingerprint_sha256 = $SourceFingerprint
        core_sha256 = (Get-FileHash -LiteralPath $CorePath -Algorithm SHA256).Hash.ToLowerInvariant()
        remote_sha256 = (Get-FileHash -LiteralPath $RemotePath -Algorithm SHA256).Hash.ToLowerInvariant()
        epub_worker_sha256 = (Get-FileHash -LiteralPath $EpubWorkerPath -Algorithm SHA256).Hash.ToLowerInvariant()
        mcp_sha256 = (Get-FileHash -LiteralPath $McpPath -Algorithm SHA256).Hash.ToLowerInvariant()
        musicvideo_sha256 = (Get-FileHash -LiteralPath $MusicvideoPath -Algorithm SHA256).Hash.ToLowerInvariant()
        browser_host_sha256 = (Get-FileHash -LiteralPath $BrowserHostPath -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    if ($DebugAssertions) { $manifest.debug_assertions = $true }
    $json = $manifest | ConvertTo-Json -Depth 3
    [System.IO.File]::WriteAllText($Path, $json, (New-Object System.Text.UTF8Encoding($false)))
}

function Assert-SmokeBuildManifest {
    param(
        [string] $Path,
        [string] $ExpectedSourceFingerprint,
        [string] $CorePath,
        [string] $RemotePath,
        [string] $EpubWorkerPath,
        [string] $McpPath,
        [string] $MusicvideoPath,
        [string] $BrowserHostPath,
        [bool] $TestScript = $true,
        [switch] $DebugAssertions
    )
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "[portable-smoke-build] diagnostic build manifest not found: $Path"
    }
    try {
        $manifest = Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json
    }
    catch {
        throw "[portable-smoke-build] invalid diagnostic build manifest: $Path"
    }
    $expectedFeatures = @(if ($TestScript) { 'portable'; 'test-script' } else { 'portable' })
    $expectedFlavor = if ($TestScript) { 'portable-test-script' } else { 'portable' }
    if ($DebugAssertions) { $expectedFlavor += '-debug-assertions' }
    $features = @($manifest.features)
    if ($manifest.schema_version -ne 1 -or
        $manifest.artifact_flavor -ne $expectedFlavor -or
        $manifest.cargo_profile -ne 'release' -or
        $features.Count -ne $expectedFeatures.Count -or
        ($features -join ',') -cne ($expectedFeatures -join ',')) {
        throw '[portable-smoke-build] manifest does not describe the requested portable release flavor'
    }
    $debugProperty = $manifest.PSObject.Properties['debug_assertions']
    if ($DebugAssertions -and ($null -eq $debugProperty -or $debugProperty.Value -isnot [bool] -or -not $debugProperty.Value)) {
        throw '[portable-smoke-build] manifest does not prove debug assertions were enabled'
    }
    if (-not $DebugAssertions -and $null -ne $debugProperty -and $debugProperty.Value) {
        throw '[portable-smoke-build] debug-assertion artifacts cannot be used for release checks'
    }
    if ($manifest.source_fingerprint_sha256 -ne $ExpectedSourceFingerprint) {
        throw '[portable-smoke-build] source changed since the diagnostic artifact was built; rerun without -SkipBuild'
    }
    $coreHash = (Get-FileHash -LiteralPath $CorePath -Algorithm SHA256).Hash.ToLowerInvariant()
    $remoteHash = (Get-FileHash -LiteralPath $RemotePath -Algorithm SHA256).Hash.ToLowerInvariant()
    $epubWorkerHash = (Get-FileHash -LiteralPath $EpubWorkerPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $mcpHash = (Get-FileHash -LiteralPath $McpPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $musicvideoHash = (Get-FileHash -LiteralPath $MusicvideoPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $browserHostHash = (Get-FileHash -LiteralPath $BrowserHostPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($manifest.core_sha256 -ne $coreHash -or $manifest.remote_sha256 -ne $remoteHash -or
        $manifest.epub_worker_sha256 -ne $epubWorkerHash -or $manifest.mcp_sha256 -ne $mcpHash -or
        $manifest.musicvideo_sha256 -ne $musicvideoHash -or $manifest.browser_host_sha256 -ne $browserHostHash) {
        throw '[portable-smoke-build] diagnostic artifact hash does not match its build manifest'
    }
}

# Optional code signing (Certum / SimplySign). Assert the certificate up front
# when -Sign is set (SimplySign Desktop must be logged in). See sign-files.ps1.
if ($Sign) {
    . (Join-Path $PSScriptRoot 'sign-files.ps1')
    Assert-MivSignReady
}

# ---------------------------------------------------------------------------
# LIBCLANG_PATH (ffmpeg-sys-the-third bindgen). Mirror of build-release.ps1.
# ---------------------------------------------------------------------------
function Ensure-LibclangPath {
    if ($env:LIBCLANG_PATH -and (Test-Path (Join-Path $env:LIBCLANG_PATH 'libclang.dll'))) { return }
    $candidates = @(
        'C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Tools\Llvm\x64\bin',
        'C:\Program Files (x86)\Microsoft Visual Studio\17\BuildTools\VC\Tools\Llvm\x64\bin',
        'C:\Program Files\LLVM\bin'
    )
    foreach ($dir in $candidates) {
        if (Test-Path (Join-Path $dir 'libclang.dll')) {
            $env:LIBCLANG_PATH = $dir
            Write-Host "[portable] using LIBCLANG_PATH=$dir"
            return
        }
    }
}

# ---------------------------------------------------------------------------
# Read package version from Cargo.toml (first `version = "x"` under [package]).
# ---------------------------------------------------------------------------
$cargoToml = Get-Content (Join-Path $repoRoot 'Cargo.toml')
$version = $null
foreach ($line in $cargoToml) {
    if ($line -match '^version\s*=\s*"([^"]+)"') { $version = $Matches[1]; break }
}
if (-not $version) { throw "[portable] could not parse version from Cargo.toml" }
Write-Host "[portable] version = $version"

# Resolve every build/package output before deciding which processes may lock it.
# --target-dir below deliberately overrides CARGO_TARGET_DIR for portable flavor isolation.
$portableTargetName = if ($SmokeTestScript) { 'target-portable-test-script' } else { 'target-portable' }
if ($DebugAssertions) { $portableTargetName += '-debug-assertions' }
$portableTargetDir = Join-Path $repoRoot $portableTargetName
$coreExe = Join-Path $portableTargetDir 'release\mimageviewer-core.exe'
$remoteExe = Join-Path $portableTargetDir 'release\mimageviewer-remote.exe'
$epubWorkerExe = Join-Path $portableTargetDir 'release\mimageviewer-epub-pdf.exe'
$mcpExe = Join-Path $portableTargetDir 'release\mimageviewer-mcp.exe'
$browserHostExe = Join-Path $portableTargetDir 'release\mimageviewer-browser-host.exe'
$musicvideoExe = Join-Path $portableTargetDir 'release\mimageviewer-musicvideo.exe'
$pkgName = "mImageViewer_portable_v$version"
$distRoot = Join-Path $repoRoot 'dist'
$pkgDir = if ($DebugAssertions) {
    $packageName = if ($SmokeTestScript) { 'portable-smoke-test-script-debug-assertions-package' } else { 'portable-smoke-debug-assertions-package' }
    Join-Path $repoRoot ('target\' + $packageName)
} elseif ($SmokeTestScript) {
    Join-Path $repoRoot 'target\portable-smoke-package'
} else {
    Join-Path $distRoot $pkgName
}
$exactBuildProcessNames = @('mimageviewer', 'mimageviewer-mcp', 'mimageviewer-browser-host')
$exactBuildOutputPaths = @((Join-Path $pkgDir 'mimageviewer.exe'), (Join-Path $pkgDir 'mimageviewer-mcp.exe'), (Join-Path $pkgDir 'mimageviewer-browser-host.exe'))
if (-not $SkipBuild) { $exactBuildOutputPaths += @($mcpExe, $browserHostExe) }
$editorPackageDir = $pkgDir
. (Join-Path $PSScriptRoot 'musicvideo-build-safety.ps1')
# This also protects package replacement with -SkipBuild and -KeepRunning.
Assert-MivMusicvideoBuildOutputsIdle -OutputPaths @(
    $musicvideoExe, (Join-Path $editorPackageDir 'mimageviewer-musicvideo.exe')
)

# ---------------------------------------------------------------------------
# Stop any running core/portable instances that may lock the exe.
# Only repo-built ones (path under repo root) are touched.
# -KeepRunning skips only this block so build/package preparation can proceed
# while a portable copy is open. The default behavior remains unchanged.
# ---------------------------------------------------------------------------
$repoPrefix = ($repoRoot.TrimEnd('\') + '\').ToLower()
# Exact names only. "mimageviewer*" also matches Cargo's test harnesses
# (target\debug\build\mimageviewer\<hash>\out\mimageviewer-<hash>.exe), which live under the repo root and so pass
# the path check - stopping those killed another session's `cargo test` (backlog 5.3).
$stoppableProcessNames = @(
    'mimageviewer',
    'mimageviewer-mcp',
    'mimageviewer-browser-host',
    'mimageviewer-core',
    'mimageviewer-remote',
    'mimageviewer-epub-pdf',
    'mimageviewer-vst3-host',
    'mimageviewer-susie32'
)
if ($KeepRunning) {
    Write-Host "[portable] leaving repo-built app processes running"
} elseif ($PreserveRuntime) {
    $running = @(Get-Process -ErrorAction SilentlyContinue |
        Where-Object {
            ($stoppableProcessNames -contains $_.Name) -and
            (($exactBuildProcessNames -notcontains $_.Name) -or
                (Test-MivExactBuildProcess -Process $_ -OutputPaths $exactBuildOutputPaths))
        })
    if ($running.Count -gt 0) {
        $list = ($running | ForEach-Object { "{0}({1})" -f $_.Name, $_.Id }) -join ', '
        throw ("[portable] mImageViewer is running: {0}. -PreserveRuntime refuses to stop it; close it and retry." -f $list)
    }
} elseif (-not $SmokeTestScript -and -not $DebugAssertions) {
    Get-Process -ErrorAction SilentlyContinue |
        Where-Object { $stoppableProcessNames -contains $_.Name } |
        ForEach-Object {
            if ($exactBuildProcessNames -contains $_.Name) {
                if (Test-MivExactBuildProcess -Process $_ -OutputPaths $exactBuildOutputPaths) {
                    Write-Host "[portable] stopping $($_.Name) (PID=$($_.Id))"
                    try { Stop-Process -Id $_.Id -Force -ErrorAction Stop } catch {}
                }
                return
            }
            $p = $null
            try { $p = $_.Path } catch { $p = $null }
            if ($p -and $p.ToLower().StartsWith($repoPrefix)) {
                Write-Host "[portable] stopping $($_.Name) (PID=$($_.Id))"
                try { Stop-Process -Id $_.Id -Force -ErrorAction Stop } catch {}
            }
        }
}

# ---------------------------------------------------------------------------
# Build the portable core (no launcher; native deps NOT embedded).
#
# Build into a SEPARATE target dir (target-portable) so the portable core never
# overwrites the non-portable target\release\mimageviewer-core.exe. Sharing one
# output path let cargo hand back a stale core of the other feature flavor
# (0.5s "Finished", no Compiling line). target-* is already gitignored.
# ---------------------------------------------------------------------------
$smokeBuildManifest = Join-Path $portableTargetDir 'release\mimageviewer-core.build-manifest.json'
Assert-NoReparsePath $portableTargetDir $repoRoot 'portable-target'
& (Join-Path $PSScriptRoot 'build-vlm-worker.ps1') -RepoRoot $repoRoot -SkipBuild:$SkipBuild
Assert-MivVst3HostIdentity -RepoRoot $repoRoot
$sourceFingerprint = $null
if ($SmokeTestScript -or $DebugAssertions) {
    $sourceFingerprint = Get-MivSourceFingerprint $repoRoot
}
if (-not $SkipBuild) {
    if (($SmokeTestScript -or $DebugAssertions) -and (Test-Path -LiteralPath $smokeBuildManifest -PathType Leaf)) {
        Assert-NoReparsePath $smokeBuildManifest $repoRoot 'portable-smoke-build-manifest'
        Remove-Item -LiteralPath $smokeBuildManifest -Force
    }
    Ensure-LibclangPath
    $coreFeatures = if ($SmokeTestScript) { 'portable,test-script' } else { 'portable' }
    $assertionArgs = @(if ($DebugAssertions) { '--config'; 'profile.release.debug-assertions=true' })
    if ($DebugAssertions) { Write-Host '[portable-smoke-build] --config profile.release.debug-assertions=true' }
    $cargoExit = 0
    Push-Location $repoRoot
    try {
        Write-Host "[portable] cargo build --release --bin mimageviewer-core --features $coreFeatures --target-dir $portableTargetName"
        & cargo build --release --bin mimageviewer-core --features $coreFeatures --target-dir $portableTargetDir @assertionArgs
        $cargoExit = $LASTEXITCODE
        if ($cargoExit -eq 0) {
            Write-Host "[portable] cargo build --release -p mimageviewer-remote --bin mimageviewer-remote --features embedded-web-assets --target-dir $portableTargetName"
            & cargo build --release -p mimageviewer-remote --bin mimageviewer-remote --features embedded-web-assets --target-dir $portableTargetDir @assertionArgs
            $cargoExit = $LASTEXITCODE
        }
        if ($cargoExit -eq 0) {
            Write-Host "[portable] cargo build --release -p epub-pdf-worker --bin mimageviewer-epub-pdf --target-dir $portableTargetName"
            & cargo build --release -p epub-pdf-worker --bin mimageviewer-epub-pdf --target-dir $portableTargetDir @assertionArgs
            $cargoExit = $LASTEXITCODE
        }
        if ($cargoExit -eq 0) {
            Write-Host "[portable] cargo build --release -p mimageviewer-mcp --bin mimageviewer-mcp --target-dir $portableTargetName"
            & cargo build --release -p mimageviewer-mcp --bin mimageviewer-mcp --target-dir $portableTargetDir @assertionArgs
            $cargoExit = $LASTEXITCODE
        }
        if ($cargoExit -eq 0) {
            Write-Host "[portable] cargo build --release -p musicvideo-editor --bin mimageviewer-musicvideo --target-dir $portableTargetName"
            & cargo build --release -p musicvideo-editor --bin mimageviewer-musicvideo --target-dir $portableTargetDir @assertionArgs
            $cargoExit = $LASTEXITCODE
        }
        if ($cargoExit -eq 0) {
            Write-Host "[portable] cargo build --release -p mimageviewer-browser-host --bin mimageviewer-browser-host --target-dir $portableTargetName"
            & cargo build --release -p mimageviewer-browser-host --bin mimageviewer-browser-host --target-dir $portableTargetDir @assertionArgs
            $cargoExit = $LASTEXITCODE
        }
    }
    finally {
        Pop-Location
    }
    if ($cargoExit -ne 0) { exit $cargoExit }
    if ($SmokeTestScript -or $DebugAssertions) {
        $postBuildFingerprint = Get-MivSourceFingerprint $repoRoot
        if ($postBuildFingerprint -ne $sourceFingerprint) {
            throw '[portable-smoke-build] build sources changed during the diagnostic build; rebuild from a stable tree'
        }
    }
}
if (-not (Test-Path $coreExe)) { throw "[portable] core exe not found: $coreExe" }
if (-not (Test-Path $remoteExe)) { throw "[portable] remote service exe not found: $remoteExe" }
if (-not (Test-Path $epubWorkerExe)) { throw "[portable] EPUB worker exe not found: $epubWorkerExe" }
if (-not (Test-Path $mcpExe)) { throw "[portable] MCP exe not found: $mcpExe" }
if (-not (Test-Path $musicvideoExe)) { throw "[portable] music-video editor exe not found: $musicvideoExe" }
if (-not (Test-Path $browserHostExe)) { throw "[portable] browser host exe not found: $browserHostExe" }
Assert-NoReparsePath $browserHostExe $repoRoot 'portable-browser-host'
Assert-NoReparsePath $coreExe $repoRoot 'portable-core'
Assert-NoReparsePath $remoteExe $repoRoot 'portable-remote'
Assert-NoReparsePath $epubWorkerExe $repoRoot 'portable-epub-worker'
Assert-NoReparsePath $mcpExe $repoRoot 'portable-mcp'
Assert-NoReparsePath $musicvideoExe $repoRoot 'portable-musicvideo-editor'
if ($SmokeTestScript -or $DebugAssertions) {
    Assert-NoReparsePath $smokeBuildManifest $repoRoot 'portable-smoke-build-manifest'
    if ($SkipBuild) {
        Assert-SmokeBuildManifest $smokeBuildManifest $sourceFingerprint $coreExe $remoteExe $epubWorkerExe $mcpExe $musicvideoExe $browserHostExe -TestScript ([bool]$SmokeTestScript) -DebugAssertions:$DebugAssertions
    } else {
        Write-SmokeBuildManifest $smokeBuildManifest $sourceFingerprint $coreExe $remoteExe $epubWorkerExe $mcpExe $musicvideoExe $browserHostExe -TestScript ([bool]$SmokeTestScript) -DebugAssertions:$DebugAssertions
    }
}

# ---------------------------------------------------------------------------
# Assemble the distribution folder.
# ---------------------------------------------------------------------------
$effetuneStage = New-MivEffetuneStage -RepoRoot $repoRoot
$effetunePe = @(Get-MivPeFiles -Paths (Join-Path $effetuneStage $MivSound.BUNDLE_NAME))
if ($effetunePe.Count -eq 0) { throw '[portable] mIV Sound bundle contains no PE files' }
$expectedPackagePath = if ($DebugAssertions) {
    Join-Path $repoRoot ('target\' + $packageName)
} elseif ($SmokeTestScript) {
    Join-Path $repoRoot 'target\portable-smoke-package'
} else {
    Join-Path $repoRoot "dist\$pkgName"
}
$pkgDir = Assert-ExactPath $pkgDir $expectedPackagePath 'portable-package'
Assert-NoReparsePath (Split-Path -Parent $pkgDir) $repoRoot 'portable-package'
if (Test-Path -LiteralPath $pkgDir) {
    Assert-NoReparseTree $pkgDir 'portable-package'
    Remove-Item -LiteralPath $pkgDir -Recurse -Force
}
New-Item -ItemType Directory -Path $pkgDir | Out-Null
New-Item -ItemType Directory -Path (Join-Path $pkgDir 'models') | Out-Null
New-Item -ItemType Directory -Path (Join-Path $pkgDir 'vcrt') | Out-Null

# (source relative to repo root, destination relative to pkgDir)
Assert-MivVlmWorkerIdentity -RepoRoot $repoRoot
$copies = @(
    @{ src = 'vendor\vlm-worker\mimageviewer-vlm.exe'; dst = 'mimageviewer-vlm.exe' }
    @{ src = 'VLM-WORKER-LICENSE.txt'; dst = 'VLM-WORKER-LICENSE.txt' }
    @{ src = $coreExe; dst = 'mimageviewer.exe' }
    @{ src = $remoteExe; dst = 'mimageviewer-remote.exe' }
    @{ src = $epubWorkerExe; dst = 'mimageviewer-epub-pdf.exe' }
    @{ src = $mcpExe; dst = 'mimageviewer-mcp.exe' }
    @{ src = $browserHostExe; dst = 'mimageviewer-browser-host.exe' }
    @{ src = $musicvideoExe; dst = 'mimageviewer-musicvideo.exe' }
    @{ src = 'vendor\ffmpeg\bin\avcodec-61.dll';     dst = 'avcodec-61.dll' }
    @{ src = 'vendor\ffmpeg\bin\avformat-61.dll';    dst = 'avformat-61.dll' }
    @{ src = 'vendor\ffmpeg\bin\avutil-59.dll';      dst = 'avutil-59.dll' }
    @{ src = 'vendor\ffmpeg\bin\avfilter-10.dll';    dst = 'avfilter-10.dll' }
    @{ src = 'vendor\ffmpeg\bin\swscale-8.dll';      dst = 'swscale-8.dll' }
    @{ src = 'vendor\ffmpeg\bin\swresample-5.dll';   dst = 'swresample-5.dll' }
    @{ src = 'vendor\pdfium\bin\pdfium.dll';         dst = 'pdfium.dll' }
    @{ src = 'vendor\ort\onnxruntime.dll';           dst = 'onnxruntime.dll' }
    @{ src = 'vendor\ort\onnxruntime_providers_shared.dll'; dst = 'onnxruntime_providers_shared.dll' }
    @{ src = 'vendor\vcrt\msvcp140.dll';             dst = 'msvcp140.dll' }
    @{ src = 'vendor\vcrt\msvcp140_1.dll';           dst = 'msvcp140_1.dll' }
    @{ src = 'vendor\vcrt\vcruntime140.dll';         dst = 'vcruntime140.dll' }
    @{ src = 'vendor\vcrt\vcruntime140_1.dll';       dst = 'vcruntime140_1.dll' }
    @{ src = 'vendor\susie-worker\mimageviewer-susie32.exe'; dst = 'mimageviewer-susie32.exe' }
    @{ src = 'vendor\vst3-host\mimageviewer-vst3-host.exe'; dst = 'mimageviewer-vst3-host.exe' }
    @{ src = 'vendor\ffmpeg\LICENSE.txt';            dst = 'LICENSE-ffmpeg.txt' }
    @{ src = 'UNRAR-LICENSE.txt';                     dst = 'UNRAR-LICENSE.txt' }
    @{ src = 'LIBRAW-LICENSE.txt';                    dst = 'LIBRAW-LICENSE.txt' }
    @{ src = 'YUNET-LICENSE.txt'; dst = 'YUNET-LICENSE.txt' }
    @{ src = 'PDFIUM-LICENSE.txt'; dst = 'PDFIUM-LICENSE.txt' }
    @{ src = 'LIBAVIF-LICENSE.txt'; dst = 'LIBAVIF-LICENSE.txt' }
    @{ src = 'DAV1D-LICENSE.txt'; dst = 'DAV1D-LICENSE.txt' }
    @{ src = 'LIBYUV-LICENSE.txt'; dst = 'LIBYUV-LICENSE.txt' }
    @{ src = 'ZLIB-LICENSE.txt';                      dst = 'ZLIB-LICENSE.txt' }
    @{ src = 'LIBJPEG-TURBO-LICENSE.txt';             dst = 'LIBJPEG-TURBO-LICENSE.txt' }
    @{ src = 'vendor\egui-wgpu\LICENSE-MIT';         dst = 'egui-LICENSE-MIT.txt' }
    @{ src = 'vendor\egui-wgpu\LICENSE-APACHE';      dst = 'egui-LICENSE-APACHE.txt' }
    @{ src = 'installer\readme_portable.txt';        dst = 'readme.txt' }
)

# The host preloads a whole CRT set from vcrt/ or System32. Root CRTs above
# remain necessary for the other executables; preserve Microsoft's signatures.
foreach ($name in @('msvcp140.dll', 'msvcp140_1.dll', 'vcruntime140.dll', 'vcruntime140_1.dll')) {
    $copies += @{ src = "vendor\vcrt\$name"; dst = "vcrt\$name" }
}

# AI models loaded at runtime (must match EMBEDDED_MODELS in src/ai/model_manager.rs).
$models = @(
    'realesrgan_x4plus.onnx',
    'realesrgan_x4plus_anime_6b.onnx',
    'realesr_general_x4v3.onnx',
    'realcugan_4x_conservative.onnx',
    '4x_NMKD-Siax_200k.onnx',
    'dejpg_realplksr_otf.onnx',
    'migan.onnx',
    'face_detection_yunet_2026may.onnx'
)
foreach ($m in $models) {
    $copies += @{ src = "vendor\models\$m"; dst = "models\$m" }
}

$missing = @()
foreach ($c in $copies) {
    $src = if ([System.IO.Path]::IsPathRooted($c.src)) { $c.src } else { Join-Path $repoRoot $c.src }
    $dst = Join-Path $pkgDir $c.dst
    if (-not (Test-Path $src)) { $missing += $c.src; continue }
    Assert-NoReparsePath $src $repoRoot 'portable-package-source'
    Copy-Item -LiteralPath $src -Destination $dst -Force
}

if ($SmokeTestScript -or $DebugAssertions) {
    $manifestName = if ($DebugAssertions) { '.debug-assertions-build.json' } else { '.test-script-build.json' }
    Copy-Item -LiteralPath $smokeBuildManifest -Destination (Join-Path $pkgDir $manifestName) -Force
}

if ($missing.Count -gt 0) {
    Write-Warning "[portable] MISSING source files (package incomplete):"
    foreach ($m in $missing) { Write-Warning "  - $m" }
    throw "[portable] aborting: $($missing.Count) required file(s) missing. Run scripts/bootstrap-vendor.sh and restore models."
}

# ---------------------------------------------------------------------------
# Verify every expected destination file exists (catch silent copy failures).
# ---------------------------------------------------------------------------
$expected = $copies | ForEach-Object { Join-Path $pkgDir $_.dst }
$absent = $expected | Where-Object { -not (Test-Path $_) }
if ($absent) {
    Write-Warning "[portable] destination files missing after copy:"
    foreach ($a in $absent) { Write-Warning "  - $a" }
    throw "[portable] packaging incomplete."
}

$exeSizeMb = [math]::Round((Get-Item $coreExe).Length / 1MB, 1)
Write-Host "[portable] portable core exe size: $exeSizeMb MB (embedded native deps removed)"

# ---------------------------------------------------------------------------
# Sign the loose PE files (portable ships them uncompressed, no embedding), so
# sign the actual package copies here. onnxruntime*.dll are Microsoft-signed and
# NOT re-signed; models/*.onnx and the text files are not PE. Sign mIV Sound
# in the same fixed stage as the normal distribution, then verify and copy it.
# ---------------------------------------------------------------------------
if ($Sign) {
    $portablePe = @(
        'mimageviewer.exe',
        'mimageviewer-remote.exe',
        'mimageviewer-epub-pdf.exe',
        'mimageviewer-mcp.exe',
        'mimageviewer-browser-host.exe',
        'mimageviewer-musicvideo.exe',
        'mimageviewer-vlm.exe',
        'mimageviewer-vst3-host.exe',
        'pdfium.dll',
        'mimageviewer-susie32.exe',
        'avcodec-61.dll', 'avformat-61.dll', 'avutil-59.dll',
        'avfilter-10.dll', 'swscale-8.dll', 'swresample-5.dll'
    ) | ForEach-Object { Join-Path $pkgDir $_ }
    Write-Host "[portable] signing portable PE files"
    Invoke-MivSign -Files $portablePe -Verify
    Invoke-MivSign -Files @($effetunePe | ForEach-Object { $_.FullName }) -Verify
}

Assert-MivEffetuneStage -RepoRoot $repoRoot -SourceRoot $effetuneStage
$portableEffetune = Join-Path $pkgDir 'effetune'
New-Item -ItemType Directory -Path $portableEffetune | Out-Null
Copy-Item -LiteralPath (Join-Path $effetuneStage 'VERSION') -Destination $portableEffetune -Force
Copy-Item -LiteralPath (Join-Path $effetuneStage $MivSound.BUNDLE_NAME) -Destination $portableEffetune -Recurse -Force
Assert-MivEffetunePortablePackage -RepoRoot $repoRoot -SourceRoot $effetuneStage -PackageRoot $portableEffetune

& (Join-Path $repoRoot 'scripts\check-vcrt-pe-dependencies.ps1') `
    -InputPaths $pkgDir -RequireCompanionRuntime `
    -ReportPath 'target\vcrt-pe-reports\portable.json'

# ---------------------------------------------------------------------------
# Zip it.
# ---------------------------------------------------------------------------
if ($SmokeTestScript -or $DebugAssertions) {
    Assert-NoReparseTree $pkgDir 'portable-smoke-build'
    Write-Host ""
    Write-Host '[portable-smoke-build] DONE'
    Write-Host "  folder: $pkgDir"
    Write-Host "  manifest: $(Join-Path $pkgDir $manifestName)"
    Write-Output $pkgDir
    exit 0
}

$zipPath = Join-Path $distRoot "$pkgName.zip"
if (Test-Path $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
Assert-NoReparseTree $pkgDir 'portable-package'
Compress-Archive -Path (Join-Path $pkgDir '*') -DestinationPath $zipPath -Force
$zipSizeMb = [math]::Round((Get-Item $zipPath).Length / 1MB, 1)

Write-Host ""
Write-Host "[portable] DONE"
Write-Host "  folder: $pkgDir"
Write-Host "  zip:    $zipPath ($zipSizeMb MB)"
Write-Host ""
Write-Host "Next: extract the zip to a writable location (NOT Program Files) and run mimageviewer.exe."
Write-Host "Verify: data/ is created next to the exe; APPDATA\mimageviewer is untouched."
