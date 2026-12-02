# Build the main-library tests on this (main) PC and write a kit that a sub PC runs with
# scripts/subpc-test-run.ps1 (section 1.963). PowerShell 5.1, ASCII only.
#
# Run it through the shared heavy-job runner (it compiles):
#   run-heavy.ps1 -Owner "<who>" -WorkDir C:\home\mimageviewer -Command ".\scripts\subpc-test-pack.ps1"
#
# The test binaries embed env!("CARGO_MANIFEST_DIR") (an absolute path) and read source,
# testdata, vendor and target files under it, so the sub PC must place the files at the SAME
# absolute path. The kit therefore records the repository root, and the sub PC mirrors:
#   source.zip  every git-tracked file (always rebuilt)
#   vendor.zip  the gitignored run-time files (vendor DLLs/models/samples, the fake VLM worker);
#               rebuilt only when their fingerprint changes
#
# The build happens in a dedicated detached worktree (-RepoRoot, default C:\miv-nextest\mimageviewer),
# never in the main checkout: that path is what the sub PC writes to, and it must be a path the sub
# PC does not otherwise use (2026-12-03: C:\home\mimageviewer is the sub PC's own clone). The
# worktree is created on first use, switched to -Ref (default master) on every run, and its
# gitignored vendor paths are mirrored from -VendorFrom (default: the main checkout).
[CmdletBinding()]
param(
    [string] $RepoRoot = 'C:\miv-nextest\mimageviewer',
    [string] $Ref = 'master',
    [string] $VendorFrom = '',
    [string] $OutDir = 'C:\home\mimageviewer-subpc\nextest-kit',
    # Tests that cannot run on a PC without the build toolchain. Keep this list short and
    # documented in docs/development-build-and-test.md.
    [string[]] $ExcludeTests = @('agent_ipc::tests::stdio_exe_uses_real_core_fixture_handlers'),
    [switch] $AllowDirty,
    [switch] $ForceVendor
)
$ErrorActionPreference = 'Stop'
function Write-Pack([string] $m) { Write-Host ("[subpc-pack {0}] {1}" -f (Get-Date -Format HH:mm:ss), $m) }

# 0. The dedicated build worktree.
function Resolve-MivPath([string] $p) {
    # Relative paths resolve against the PowerShell location (not the .NET current directory).
    return $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($p).TrimEnd('\', '/')
}
function Get-MivLinksOnPath([string] $p) {
    # Junctions / symbolic links on $p and every existing ancestor.
    $found = @()
    $probe = $p
    while ($probe -and -not (Test-Path -LiteralPath $probe)) { $probe = Split-Path -Parent $probe }
    if ($probe) {
        $cursor = Get-Item -LiteralPath $probe -Force
        while ($cursor) {
            if ($cursor.Attributes -band [IO.FileAttributes]::ReparsePoint) { $found += $cursor.FullName }
            $cursor = $cursor.Parent
        }
    }
    return ,$found
}
$buildMarker = '.miv-nextest-build-root'
$scriptRepo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path.TrimEnd('\')
$wtFirst = @(& git -C $scriptRepo worktree list --porcelain | Where-Object { $_ -like 'worktree *' }) | Select-Object -First 1
if ($LASTEXITCODE -ne 0 -or -not $wtFirst) { throw 'git worktree list failed' }
$mainTree = [IO.Path]::GetFullPath($wtFirst.Substring(9)).TrimEnd('\')
$VendorFrom = if ($VendorFrom) { Resolve-MivPath $VendorFrom } else { $mainTree }
$RepoRoot = Resolve-MivPath $RepoRoot
$OutDir = Resolve-MivPath $OutDir
if ($RepoRoot -ieq $mainTree) { throw "RepoRoot must be the dedicated build worktree, not the main checkout ($mainTree)" }
if (($OutDir + '\').StartsWith($RepoRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { throw "OutDir must be outside the build worktree ($RepoRoot)" }
$probe = Split-Path -Parent $RepoRoot
while ($probe) {
    if (Test-Path -LiteralPath (Join-Path $probe '.git')) { throw "RepoRoot must not be inside another git work tree ($probe)" }
    $probe = Split-Path -Parent $probe
}
$links = Get-MivLinksOnPath $RepoRoot
if ($links.Count -gt 0) { throw ("junction / symbolic link on the build worktree path: {0}" -f ($links -join ', ')) }

# One pack at a time per build worktree and per kit folder: from the checkout until the manifest is
# written, another pack must not switch the worktree or overwrite the kit. The OS releases the
# locks when this process ends.
$parent = Split-Path -Parent $RepoRoot
New-Item -ItemType Directory -Force -Path $parent, $OutDir | Out-Null
$packLocks = @()
foreach ($lockPath in @(($RepoRoot + '.pack.lock'), (Join-Path $OutDir '.pack.lock'))) {
    try { $packLocks += [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None') }
    catch { foreach ($l in $packLocks) { $l.Dispose() }; throw "another subpc-test-pack is running ($lockPath is in use)" }
}

$targetCommit = (& git -C $scriptRepo rev-parse --verify ($Ref + '^{commit}'))
if ($LASTEXITCODE -ne 0) { throw "unknown ref: $Ref" }
$targetCommit = $targetCommit.Trim()
if (-not (Test-Path -LiteralPath $RepoRoot)) {
    Write-Pack "creating the dedicated build worktree $RepoRoot"
    & git -C $scriptRepo worktree add --detach $RepoRoot $targetCommit
    if ($LASTEXITCODE -ne 0) { throw 'git worktree add failed' }
    [IO.File]::WriteAllText((Join-Path $RepoRoot $buildMarker), "dedicated build worktree of scripts/subpc-test-pack.ps1`r`n")
}
if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $buildMarker) -PathType Leaf)) {
    throw "$RepoRoot was not created by subpc-test-pack.ps1 (no $buildMarker); it is not switched or overwritten"
}
$commonHere = (& git -C $scriptRepo rev-parse --path-format=absolute --git-common-dir)
$commonThere = (& git -C $RepoRoot rev-parse --path-format=absolute --git-common-dir)
if ($LASTEXITCODE -ne 0 -or -not $commonThere) { throw "$RepoRoot is not a git worktree" }
$commonHere = [IO.Path]::GetFullPath($commonHere.Trim()).TrimEnd('\')
$commonThere = [IO.Path]::GetFullPath($commonThere.Trim()).TrimEnd('\')
if ($commonHere -ine $commonThere) { throw "$RepoRoot is a worktree of another repository ($commonThere)" }
$pending = @(& git -C $RepoRoot status --porcelain --untracked-files=no)
if ($pending.Count -gt 0 -and -not $AllowDirty) { throw "the build worktree has uncommitted changes ($($pending.Count)); it must stay clean" }
# Before checkout, mirroring or building: refuse any link inside the worktree that git, robocopy or
# cargo would write through. The whole tree except target is scanned; target only to depth 3
# (target\<profile>\deps\...), since it holds hundreds of thousands of files and cargo creates
# no links itself.
$linkScan = @()
foreach ($top in @(Get-ChildItem -LiteralPath $RepoRoot -Force)) {
    if ($top.Attributes -band [IO.FileAttributes]::ReparsePoint) { $linkScan += $top.FullName; continue }
    if (-not $top.PSIsContainer -or $top.Name -eq '.git') { continue }
    if ($top.Name -eq 'target') {
        $linkScan += @(Get-ChildItem -LiteralPath $top.FullName -Recurse -Depth 3 -Force -Attributes ReparsePoint -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
    } else {
        $linkScan += @(Get-ChildItem -LiteralPath $top.FullName -Recurse -Force -Attributes ReparsePoint -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
    }
}
if ($linkScan.Count -gt 0) { throw ("junction / symbolic link in the build worktree; nothing was changed: {0}" -f (($linkScan | Select-Object -Unique -First 20) -join ', ')) }
& git -C $RepoRoot checkout --quiet --detach $targetCommit
if ($LASTEXITCODE -ne 0) { throw "git checkout $targetCommit failed" }

$vendorPaths = @(
    'vendor/pdfium', 'vendor/ort', 'vendor/ffmpeg', 'vendor/models', 'vendor/susie-worker',
    'vendor/twemoji', 'vendor/vst3-host', 'vendor/effetune-mixwright', 'vendor/miv-sound',
    'vendor/libraw', 'vendor/raw-samples', 'vendor/vlm-worker', 'vendor/libavif',
    # Built by rustc on the first run of ai/vlm_worker_tests.rs fake_worker(); the sub PC has
    # no MSVC linker, so the cached exe travels with the kit.
    'target/vlm-fake-worker'
)

# Mirror the gitignored vendor paths from the main checkout (the build needs them; never a junction).
foreach ($p in $vendorPaths) {
    if ($p -notlike 'vendor/*') { continue }
    $from = Join-Path $VendorFrom $p
    $to = Join-Path $RepoRoot $p
    if (-not (Test-Path -LiteralPath $from)) { throw "missing $from (see docs/native-dependencies.md)" }
    & robocopy $from $to /MIR /XJ /NP /NFL /NDL /NJH /NJS /R:2 /W:5 | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "robocopy $from failed ($LASTEXITCODE)" }
}

Push-Location -LiteralPath $RepoRoot
try {
    # 1. Source identity.
    $commit = (& git rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'git rev-parse failed' }
    $dirty = @(& git status --porcelain --untracked-files=no)
    if ($dirty.Count -gt 0 -and -not $AllowDirty) {
        throw "Tracked files have uncommitted changes ($($dirty.Count)); commit them or pass -AllowDirty."
    }
    Write-Pack "repo=$RepoRoot commit=$commit dirty=$($dirty.Count)"
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

    # The viewer-context static audit that test-lib-full.ps1 runs before every full run. It
    # needs the build toolchain, so it runs here rather than on the sub PC.
    . (Join-Path $RepoRoot 'scripts\test-tools-common.ps1')
    $auditExit = Invoke-MivViewerContextAudit $RepoRoot
    if ($auditExit -ne 0) { throw "viewer context audit failed ($auditExit); no kit was written" }

    # 2. Test archive (builds the lib tests when needed).
    & (Join-Path $RepoRoot 'scripts\setup-test-dlls.ps1') -RepoRoot $RepoRoot -CargoProfile test
    $archive = Join-Path $OutDir 'miv-lib-tests.tar.zst'
    $sw = [Diagnostics.Stopwatch]::StartNew()
    & cargo nextest archive -p mimageviewer --lib --cargo-profile test --archive-file $archive
    if ($LASTEXITCODE -ne 0) { throw "cargo nextest archive failed: $LASTEXITCODE" }
    Write-Pack ("archive {0:N0} MB in {1:N0}s (includes the build)" -f ((Get-Item -LiteralPath $archive).Length / 1MB), $sw.Elapsed.TotalSeconds)

    # 3. Fake VLM worker cache for exactly this source of tests/support/vlm_fake_worker.rs.
    $fakeHash = (Get-FileHash -LiteralPath (Join-Path $RepoRoot 'tests\support\vlm_fake_worker.rs') -Algorithm SHA256).Hash.ToLowerInvariant()
    $fakeExe = Join-Path $RepoRoot "target\vlm-fake-worker\$fakeHash\vlm-fake-worker.exe"
    if (-not (Test-Path -LiteralPath $fakeExe)) {
        Write-Pack 'building the fake VLM worker cache (one focused test)'
        & cargo nextest run -p mimageviewer --lib --cargo-profile test -E 'test(/byte_rgb_roundtrip_preserves_cr_lf_nul_ctrl_z_and_high_bytes/)'
        if ($LASTEXITCODE -ne 0) { throw "fake worker test failed: $LASTEXITCODE" }
        if (-not (Test-Path -LiteralPath $fakeExe)) { throw "fake worker cache missing after the test: $fakeExe" }
    }

    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    function New-MivZip([string] $zipPath, [string[]] $relativeFiles) {
        $tmpZip = $zipPath + '.partial'
        if (Test-Path -LiteralPath $tmpZip) { Remove-Item -LiteralPath $tmpZip -Force }
        $zip = [IO.Compression.ZipFile]::Open($tmpZip, 'Create')
        try {
            foreach ($f in $relativeFiles) {
                $name = $f.Replace([string][char]92, '/')
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $RepoRoot $f), $name, [IO.Compression.CompressionLevel]::Fastest)
            }
        } finally { $zip.Dispose() }
        Move-Item -LiteralPath $tmpZip -Destination $zipPath -Force
    }

    # 4. Source (git-tracked files, working-tree bytes).
    $tracked = @(& git -c core.quotepath=off ls-files)
    if ($LASTEXITCODE -ne 0) { throw 'git ls-files failed' }
    $tracked = @($tracked | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf })
    $sw.Restart()
    $sourceZip = Join-Path $OutDir 'source.zip'
    New-MivZip $sourceZip $tracked
    Write-Pack ("source.zip {0} files {1:N0} MB in {2:N0}s" -f $tracked.Count, ((Get-Item -LiteralPath $sourceZip).Length / 1MB), $sw.Elapsed.TotalSeconds)

    # 5. Vendor (gitignored run-time files), only when the fingerprint changed.
    $vendorFiles = New-Object System.Collections.Generic.List[string]
    $fingerprint = New-Object System.Text.StringBuilder
    foreach ($p in $vendorPaths) {
        $full = Join-Path $RepoRoot $p
        if (-not (Test-Path -LiteralPath $full)) { throw "missing vendor path: $p (see docs/native-dependencies.md)" }
        foreach ($item in @(Get-ChildItem -LiteralPath $full -Recurse -File -Force | Sort-Object FullName)) {
            $rel = $item.FullName.Substring($RepoRoot.Length + 1)
            $vendorFiles.Add($rel)
            [void]$fingerprint.AppendLine(('{0}|{1}|{2}' -f $rel, $item.Length, $item.LastWriteTimeUtc.Ticks))
        }
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    $vendorId = -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($fingerprint.ToString())) | ForEach-Object { $_.ToString('x2') })
    $vendorZip = Join-Path $OutDir 'vendor.zip'
    $manifestPath = Join-Path $OutDir 'manifest.json'
    $previousVendorId = $null
    if (Test-Path -LiteralPath $manifestPath) {
        try { $previousVendorId = (ConvertFrom-Json ([IO.File]::ReadAllText($manifestPath))).vendor_id } catch { }
    }
    if ($ForceVendor -or $previousVendorId -ne $vendorId -or -not (Test-Path -LiteralPath $vendorZip)) {
        $sw.Restart()
        New-MivZip $vendorZip ([string[]]$vendorFiles)
        Write-Pack ("vendor.zip {0} files {1:N0} MB in {2:N0}s (vendor_id changed)" -f $vendorFiles.Count, ((Get-Item -LiteralPath $vendorZip).Length / 1MB), $sw.Elapsed.TotalSeconds)
    } else {
        Write-Pack 'vendor.zip unchanged (same vendor_id)'
    }

    # 6. Runner, nextest and manifest.
    Copy-Item -LiteralPath (Join-Path $RepoRoot 'scripts\subpc-test-run.ps1') -Destination $OutDir -Force
    $nextest = (Get-Command cargo-nextest -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    Copy-Item -LiteralPath $nextest -Destination (Join-Path $OutDir 'cargo-nextest.exe') -Force
    $filter = 'all()'
    foreach ($t in $ExcludeTests) { $filter += " - test(=$t)" }
    $manifest = [ordered]@{
        schema = 1
        commit = $commit
        dirty_files = $dirty.Count
        created_utc = [DateTime]::UtcNow.ToString('o')
        created_on = $env:COMPUTERNAME
        workspace_root = $RepoRoot
        filter = $filter
        excluded_tests = $ExcludeTests
        vendor_id = $vendorId
        vendor_paths = $vendorPaths
        archive_sha256 = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
        source_sha256 = (Get-FileHash -LiteralPath $sourceZip -Algorithm SHA256).Hash
        vendor_sha256 = (Get-FileHash -LiteralPath $vendorZip -Algorithm SHA256).Hash
        nextest_version = ((& $nextest nextest --version) | Select-Object -First 1)
    }
    [IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding($false)))
    Write-Pack "kit ready: $OutDir (commit $commit)"
} finally {
    Pop-Location
    foreach ($l in $packLocks) { $l.Dispose() }
}
