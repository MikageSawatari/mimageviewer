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
[CmdletBinding()]
param(
    [string] $RepoRoot = '',
    [string] $OutDir = 'C:\home\mimageviewer-subpc\nextest-kit',
    # Tests that cannot run on a PC without the build toolchain. Keep this list short and
    # documented in docs/development-build-and-test.md.
    [string[]] $ExcludeTests = @('agent_ipc::tests::stdio_exe_uses_real_core_fixture_handlers'),
    [switch] $AllowDirty,
    [switch] $ForceVendor
)
$ErrorActionPreference = 'Stop'
if (-not $RepoRoot) { $RepoRoot = Join-Path $PSScriptRoot '..' }
$RepoRoot = (Resolve-Path -LiteralPath $RepoRoot).Path.TrimEnd('\')
function Write-Pack([string] $m) { Write-Host ("[subpc-pack {0}] {1}" -f (Get-Date -Format HH:mm:ss), $m) }

$vendorPaths = @(
    'vendor/pdfium', 'vendor/ort', 'vendor/ffmpeg', 'vendor/models', 'vendor/susie-worker',
    'vendor/twemoji', 'vendor/vst3-host', 'vendor/effetune-mixwright', 'vendor/miv-sound',
    'vendor/libraw', 'vendor/raw-samples', 'vendor/vlm-worker', 'vendor/libavif',
    # Built by rustc on the first run of ai/vlm_worker_tests.rs fake_worker(); the sub PC has
    # no MSVC linker, so the cached exe travels with the kit.
    'target/vlm-fake-worker'
)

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
    . (Join-Path $PSScriptRoot 'test-tools-common.ps1')
    $auditExit = Invoke-MivViewerContextAudit $RepoRoot
    if ($auditExit -ne 0) { throw "viewer context audit failed ($auditExit); no kit was written" }

    # 2. Test archive (builds the lib tests when needed).
    & (Join-Path $PSScriptRoot 'setup-test-dlls.ps1') -RepoRoot $RepoRoot -CargoProfile test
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
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'subpc-test-run.ps1') -Destination $OutDir -Force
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
} finally { Pop-Location }
