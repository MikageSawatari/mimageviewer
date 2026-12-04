# Run the main-library tests on a sub PC from a kit made by scripts/subpc-test-pack.ps1 on the
# main PC (section 1.963). Only test executables run; the product (mImageViewer) is never started.
# PowerShell 5.1, ASCII only. Steps, in order:
#   -Step fetch   copy the kit from the main PC (\\tsclient) to -Kit
#   -Step check   print this PC's state; stops on anything that would make the run invalid
#   -Step sync    place source + vendor files at the workspace path recorded in the kit
#   -Step start   start the test run as a separate hidden process and return at once
#   -Step status  show progress, or the summary when the run has finished
# (-Step run is what -Step start launches; it can also be run in the foreground.)
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][ValidateSet('fetch', 'check', 'sync', 'start', 'status', 'run')][string] $Step,
    [string] $Kit = 'C:\miv-subpc-test\nextest-kit',
    [string] $Source = '\\tsclient\C\home\mimageviewer-subpc\nextest-kit',
    [string] $ReturnRoot = '\\tsclient\C\home\mimageviewer-subpc\nextest-kit-results',
    [int] $Threads = 0
)
$ErrorActionPreference = 'Stop'
$Kit = $Kit.TrimEnd('\')
$markerName = '.miv-subpc-test-copy'
$runDir = Join-Path $Kit 'run'
$logPath = Join-Path $runDir 'nextest.log'
$consolePath = Join-Path $runDir 'console.txt'
$summaryPath = Join-Path $runDir 'summary.json'
function Write-Run([string] $m) { Write-Host ("[subpc-run {0}] {1}" -f (Get-Date -Format HH:mm:ss), $m) }
function Read-Manifest {
    $p = Join-Path $Kit 'manifest.json'
    if (-not (Test-Path -LiteralPath $p)) { Write-Run "STOP: no manifest at $p (run -Step fetch first)"; exit 3 }
    return (ConvertFrom-Json ([IO.File]::ReadAllText($p)))
}
function ConvertTo-QuotedArgument([string] $Value) {
    # Windows CommandLineToArgvW / CRT quoting, including trailing backslashes
    # (same rule as ConvertTo-MivNativeArgument in test-tools-common.ps1).
    $q = [regex]::Replace($Value, '(\\*)"', '$1$1\"')
    $q = [regex]::Replace($q, '(\\+)$', '$1$1')
    return '"' + $q + '"'
}
function Get-LinkedPaths([string] $ws) {
    # Junctions / symbolic links on the workspace path or its existing ancestors, and (when it
    # exists) anywhere below it. Checked before anything is created or deleted.
    $links = New-Object System.Collections.Generic.List[string]
    $probe = $ws
    while ($probe -and -not (Test-Path -LiteralPath $probe)) { $probe = Split-Path -Parent $probe }
    if ($probe) {
        $cursor = Get-Item -LiteralPath $probe -Force
        while ($cursor) {
            if ($cursor.Attributes -band [IO.FileAttributes]::ReparsePoint) { $links.Add($cursor.FullName) }
            $cursor = $cursor.Parent
        }
    }
    if (Test-Path -LiteralPath $ws) {
        Get-ChildItem -LiteralPath $ws -Recurse -Force -Attributes ReparsePoint -ErrorAction SilentlyContinue |
            ForEach-Object { $links.Add($_.FullName) }
    }
    return ,$links
}
function Get-WorkspaceState([string] $ws) {
    if (-not (Test-Path -LiteralPath $ws)) { return 'free' }
    if (Test-Path -LiteralPath (Join-Path $ws $markerName)) { return 'ours' }
    return 'foreign'
}
function Get-EnclosingGitTree([string] $ws) {
    # A .git (folder or file) on an existing ancestor means the workspace would sit inside
    # someone's git work tree (2026-12-03: the first kit pointed into the sub PC's own clone).
    $probe = Split-Path -Parent $ws
    while ($probe) {
        if (Test-Path -LiteralPath (Join-Path $probe '.git')) { return $probe }
        $probe = Split-Path -Parent $probe
    }
    return $null
}
function Test-NightWindow {
    # The sub PC runs the nightly combination test from 01:00 to 07:00. A run takes about
    # 25 minutes, so nothing starts from 00:00 until 07:00.
    $h = (Get-Date).Hour
    return ($h -lt 7)
}

if ($Step -eq 'fetch') {
    New-Item -ItemType Directory -Force -Path $Kit | Out-Null
    $sw = [Diagnostics.Stopwatch]::StartNew()
    & robocopy $Source $Kit manifest.json miv-lib-tests.tar.zst source.zip vendor.zip cargo-nextest.exe subpc-test-run.ps1 /NP /NFL /NDL /NJH /R:2 /W:5
    $rc = $LASTEXITCODE
    $sw.Stop()
    if ($rc -ge 8) { Write-Run "STOP: robocopy failed (exit $rc)"; exit 3 }
    $m = Read-Manifest
    $bad = @()
    foreach ($pair in @(@('miv-lib-tests.tar.zst', $m.archive_sha256), @('source.zip', $m.source_sha256), @('vendor.zip', $m.vendor_sha256))) {
        $h = (Get-FileHash -LiteralPath (Join-Path $Kit $pair[0]) -Algorithm SHA256).Hash
        if ($h -ne $pair[1]) { $bad += $pair[0] }
    }
    if ($bad.Count -gt 0) { Write-Run ("STOP: hash mismatch: {0} (the main PC may still be writing the kit)" -f ($bad -join ', ')); exit 3 }
    $mb = (Get-ChildItem -LiteralPath $Kit -File | Measure-Object Length -Sum).Sum / 1MB
    Write-Run ("fetched commit {0} ({1:N0} MB in kit) in {2:N0}s; hashes match" -f $m.commit, $mb, $sw.Elapsed.TotalSeconds)
    exit 0
}

if ($Step -eq 'check') {
    $m = Read-Manifest
    $stop = $false
    Write-Run ("computer={0} os={1}" -f $env:COMPUTERNAME, (Get-CimInstance Win32_OperatingSystem).Caption)
    $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
    Write-Run ("cpu={0} cores={1} threads={2}" -f $cpu.Name.Trim(), $cpu.NumberOfCores, $cpu.NumberOfLogicalProcessors)
    $free = (Get-PSDrive C).Free / 1GB
    Write-Run ("C: free {0:N1} GB" -f $free)
    if ($free -lt 20) { Write-Run 'STOP: less than 20 GB free on C:'; $stop = $true }
    Write-Run ("kit commit={0} created={1} workspace={2}" -f $m.commit, $m.created_utc, $m.workspace_root)
    foreach ($dll in @('vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll')) {
        if (-not (Test-Path "$env:SystemRoot\System32\$dll")) { Write-Run "STOP: $dll is missing from System32"; $stop = $true }
    }
    if (Get-Command nvidia-smi -ErrorAction SilentlyContinue) {
        Write-Run ('gpu: ' + ((& nvidia-smi --query-gpu=name,memory.total,driver_version --format=csv,noheader) -join ' | '))
    } else { Write-Run 'gpu: nvidia-smi not found' }
    if (@(Get-Process -Name 'WindowsSandbox*' -ErrorAction SilentlyContinue).Count -gt 0) {
        Write-Run 'STOP: Windows Sandbox is running (nightly test); run later'; $stop = $true
    }
    $running = @(Get-CimInstance Win32_Process -Filter "Name = 'cargo-nextest.exe'" -ErrorAction SilentlyContinue)
    if ($running.Count -gt 0) { Write-Run 'STOP: a cargo-nextest run is already in progress'; $stop = $true }
    Write-Run ("mImageViewer processes: {0}" -f @(Get-Process -Name 'mimageviewer*' -ErrorAction SilentlyContinue).Count)
    foreach ($t in @('python', 'ffmpeg', 'exiftool')) {
        $c = Get-Command $t -ErrorAction SilentlyContinue
        Write-Run ("{0} on PATH: {1}" -f $t, $(if ($c) { $c.Source } else { 'no' }))
    }
    Write-Run ("meiryo.ttc: {0}" -f (Test-Path "$env:SystemRoot\Fonts\meiryo.ttc"))
    $state = Get-WorkspaceState $m.workspace_root
    Write-Run "workspace path state: $state"
    if ($state -eq 'foreign') { Write-Run "STOP: $($m.workspace_root) exists and was not made by this script"; $stop = $true }
    $gitTree = Get-EnclosingGitTree $m.workspace_root
    if ($gitTree) { Write-Run "STOP: the workspace would be inside the git work tree $gitTree"; $stop = $true }
    if (Test-NightWindow) { Write-Run 'STOP: 00:00-07:00 is reserved for the nightly test; run after 07:00'; $stop = $true }
    if ($stop) { exit 3 }
    exit 0
}

if ($Step -eq 'sync') {
    $m = Read-Manifest
    $ws = $m.workspace_root
    if ((Get-WorkspaceState $ws) -eq 'foreign') { Write-Run "STOP: $ws exists and was not made by this script"; exit 3 }
    $gitTree = Get-EnclosingGitTree $ws
    if ($gitTree) { Write-Run "STOP: the workspace would be inside the git work tree $gitTree; nothing was changed"; exit 3 }
    # Creating, deleting and mirroring must stay inside the copy: refuse any junction / symlink on
    # the workspace path, its existing ancestors or anywhere below it (robocopy /MIR follows them
    # otherwise). Checked before the workspace or its marker is created.
    $links = Get-LinkedPaths $ws
    if ($links.Count -gt 0) {
        Write-Run 'STOP: junctions or symbolic links in or above the workspace; nothing was changed:'
        $links | Select-Object -First 20 | ForEach-Object { Write-Host "  $_" }
        exit 3
    }
    New-Item -ItemType Directory -Force -Path $ws | Out-Null
    $marker = Join-Path $ws $markerName
    if (-not (Test-Path -LiteralPath $marker)) {
        [IO.File]::WriteAllText($marker, "copy made by scripts/subpc-test-run.ps1; safe to delete`r`n")
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $sw = [Diagnostics.Stopwatch]::StartNew()
    # Vendor: re-extract only when the kit's vendor_id differs from the placed one.
    $vendorStamp = Join-Path $ws '.miv-subpc-vendor-id'
    $placedVendor = if (Test-Path -LiteralPath $vendorStamp) { [IO.File]::ReadAllText($vendorStamp).Trim() } else { '' }
    if ($placedVendor -ne $m.vendor_id) {
        foreach ($p in $m.vendor_paths) {
            $full = Join-Path $ws $p
            if (Test-Path -LiteralPath $full) { Remove-Item -LiteralPath $full -Recurse -Force }
        }
        [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $Kit 'vendor.zip'), $ws)
        [IO.File]::WriteAllText($vendorStamp, $m.vendor_id)
        Write-Run ("vendor placed in {0:N0}s" -f $sw.Elapsed.TotalSeconds)
    } else { Write-Run 'vendor unchanged' }
    # Source: extract to staging, then mirror onto the workspace (deletes files removed from git),
    # leaving target\, the vendor paths and the stamps alone.
    $sw.Restart()
    $staging = Join-Path $Kit 'source-staging'
    if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging -Recurse -Force }
    [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $Kit 'source.zip'), $staging)
    $excludeDirs = @((Join-Path $ws 'target')) + @($m.vendor_paths | ForEach-Object { Join-Path $ws ($_.Replace('/', '\')) })
    & robocopy $staging $ws /MIR /XD @excludeDirs /XF $markerName '.miv-subpc-vendor-id' '.miv-subpc-commit' /XJ /NP /NFL /NDL /NJH /NJS /R:2 /W:5
    $rc = $LASTEXITCODE
    Remove-Item -LiteralPath $staging -Recurse -Force
    if ($rc -ge 8) { Write-Run "STOP: robocopy /MIR failed (exit $rc)"; exit 3 }
    [IO.File]::WriteAllText((Join-Path $ws '.miv-subpc-commit'), $m.commit)
    Write-Run ("source mirrored in {0:N0}s -> {1}" -f $sw.Elapsed.TotalSeconds, $ws)
    exit 0
}

if ($Step -eq 'start') {
    $m = Read-Manifest
    $placed = Join-Path $m.workspace_root '.miv-subpc-commit'
    if (-not (Test-Path -LiteralPath $placed) -or [IO.File]::ReadAllText($placed).Trim() -ne $m.commit) {
        Write-Run 'STOP: the workspace does not hold this kit''s commit (run -Step sync first)'; exit 3
    }
    if (@(Get-CimInstance Win32_Process -Filter "Name = 'cargo-nextest.exe'" -ErrorAction SilentlyContinue).Count -gt 0) {
        Write-Run 'STOP: a cargo-nextest run is already in progress'; exit 3
    }
    if (Test-NightWindow) { Write-Run 'STOP: 00:00-07:00 is reserved for the nightly test; run after 07:00'; exit 3 }
    if (@(Get-Process -Name 'WindowsSandbox*' -ErrorAction SilentlyContinue).Count -gt 0) {
        Write-Run 'STOP: Windows Sandbox is running (nightly test); run later'; exit 3
    }
    if (Test-Path -LiteralPath $runDir) { Remove-Item -LiteralPath $runDir -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $runDir | Out-Null
    # Start-Process joins -ArgumentList with spaces, so quote every value (paths may contain spaces).
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $Kit 'subpc-test-run.ps1'), '-Step', 'run', '-Kit', $Kit, '-ReturnRoot', $ReturnRoot)
    if ($Threads -gt 0) { $argList += @('-Threads', [string]$Threads) }
    $argLineStart = ($argList | ForEach-Object { ConvertTo-QuotedArgument $_ }) -join ' '
    $p = Start-Process powershell -WindowStyle Hidden -ArgumentList $argLineStart -RedirectStandardOutput $consolePath -RedirectStandardError (Join-Path $runDir 'console-err.txt') -PassThru
    Write-Run ("started pid {0} for commit {1}; check with -Step status" -f $p.Id, $m.commit)
    exit 0
}

if ($Step -eq 'status') {
    if (Test-Path -LiteralPath $summaryPath) {
        Get-Content -LiteralPath $consolePath -Encoding UTF8 -ErrorAction SilentlyContinue | Select-Object -Last 20
        exit 0
    }
    if (-not (Test-Path -LiteralPath $logPath)) { Write-Run 'no run in progress (no log yet)'; exit 0 }
    $last = Get-Content -LiteralPath $logPath -Encoding UTF8 -Tail 400 |
        Where-Object { $_ -match '\(\s*\d+/\d+\)' } | Select-Object -Last 1
    $fails = @(Select-String -LiteralPath $logPath -Encoding UTF8 -Pattern '^\s+(FAIL|TIMEOUT|SIGSEGV|SIGABRT|ABORT) ' | Select-Object -ExpandProperty Line)
    Write-Run ("running; latest: {0}" -f $(if ($last) { $last.Trim() } else { '(no finished test yet)' }))
    Write-Run ("failures so far: {0}" -f $fails.Count)
    $fails | Select-Object -First 10 | ForEach-Object { Write-Host "  $_" }
    exit 0
}

# -Step run
$m = Read-Manifest
$ws = $m.workspace_root
New-Item -ItemType Directory -Force -Path $runDir | Out-Null
$tmp = Join-Path $Kit 'tmp'
if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force }
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$env:TEMP = $tmp; $env:TMP = $tmp
$env:NEXTEST_TEST_THREADS = $(if ($Threads -gt 0) { [string]$Threads } elseif ($env:NEXTEST_TEST_THREADS) { $env:NEXTEST_TEST_THREADS } else { '12' })
$env:NO_COLOR = '1'
# FFmpeg DLLs are import-linked; the main PC copies them to target\<profile>\ instead.
$env:PATH = (Join-Path $ws 'vendor\ffmpeg\bin') + ';' + $env:PATH
$extractTo = Join-Path $Kit 'extract'
New-Item -ItemType Directory -Force -Path $extractTo | Out-Null
$nextest = Join-Path $Kit 'cargo-nextest.exe'
$argLine = (@('nextest', 'run', '--archive-file', (Join-Path $Kit 'miv-lib-tests.tar.zst'),
        '--workspace-remap', $ws, '--extract-to', $extractTo, '--extract-overwrite',
        '-E', $m.filter, '--ignore-default-filter', '--run-ignored', 'default',
        '--retries', '0', '--no-fail-fast', '--no-tests', 'fail',
        '--status-level', 'pass', '--final-status-level', 'fail', '--show-progress', 'counter', '--color', 'never') |
    ForEach-Object { ConvertTo-QuotedArgument $_ }) -join ' '
Write-Run ("start commit={0} threads={1}" -f $m.commit, $env:NEXTEST_TEST_THREADS)
# Run outside the workspace (rust-toolchain.toml must not reach rustup). cmd redirects the raw
# UTF-8 bytes to the log, so PowerShell never wraps native stderr lines (RemoteException) or
# re-encodes them (UTF-16).
Set-Location -LiteralPath $Kit
# With --workspace-remap, nextest writes junit under <workspace>\target\nextest\<profile>\.
# Remove the previous one first so a run that stops before writing it can never reuse it.
$junitPath = Join-Path $ws 'target\nextest\default\junit.xml'
if (Test-Path -LiteralPath $junitPath) { Remove-Item -LiteralPath $junitPath -Force }
$cmdFile = Join-Path $runDir 'run-nextest.cmd'
[IO.File]::WriteAllText($cmdFile, ("@`"{0}`" {1} > `"{2}`" 2>&1`r`n@exit /b %ERRORLEVEL%`r`n" -f $nextest, $argLine, $logPath), [Text.Encoding]::ASCII)
$sw = [Diagnostics.Stopwatch]::StartNew()
& cmd.exe /d /c $cmdFile
$code = $LASTEXITCODE
$sw.Stop()
Write-Run ("nextest exit={0} wall={1:N0}s" -f $code, $sw.Elapsed.TotalSeconds)

$summary = [ordered]@{
    schema = 1; commit = $m.commit; computer = $env:COMPUTERNAME
    finished_utc = [DateTime]::UtcNow.ToString('o'); exit_code = $code
    wall_seconds = [int]$sw.Elapsed.TotalSeconds; threads = [int]$env:NEXTEST_TEST_THREADS
    filter = $m.filter
}
$failed = New-Object System.Collections.Generic.List[string]
if (Test-Path -LiteralPath $junitPath) {
    Copy-Item -LiteralPath $junitPath -Destination (Join-Path $runDir 'junit.xml') -Force
    [xml]$x = [IO.File]::ReadAllText($junitPath)
    $suites = $x.testsuites
    $skipped = 0
    foreach ($s in $suites.testsuite) {
        $skipped += [int]$s.skipped
        foreach ($tc in $s.testcase) { if ($tc.failure -or $tc.error) { $failed.Add($tc.name) } }
    }
    $summary.tests_listed = [int]$suites.tests
    $summary.skipped = $skipped
    $summary.executed = [int]$suites.tests - $skipped
    $summary.failed = $failed.Count
    $summary.passed = $summary.executed - $failed.Count
    $summary.test_seconds = [double]$suites.time
} else { $summary.junit = 'missing'; Write-Run 'junit.xml was not written by this run' }
# The one verdict to read: nextest succeeded AND this run's junit shows tests ran with no failure.
$summary.ok = ($code -eq 0) -and $summary.Contains('executed') -and ($summary.executed -gt 0) -and ($failed.Count -eq 0)
[IO.File]::WriteAllLines((Join-Path $runDir 'failed-tests.txt'), [string[]]@($failed | Sort-Object), (New-Object Text.UTF8Encoding($false)))
[IO.File]::WriteAllText($summaryPath, ($summary | ConvertTo-Json), (New-Object Text.UTF8Encoding($false)))
$summary.GetEnumerator() | ForEach-Object { Write-Run ("{0} = {1}" -f $_.Key, $_.Value) }
$dest = Join-Path $ReturnRoot ("{0}-{1}-{2}" -f (Get-Date -Format 'yyyyMMdd-HHmm'), $m.commit.Substring(0, 9), $env:COMPUTERNAME)
try {
    New-Item -ItemType Directory -Force -Path $dest -ErrorAction Stop | Out-Null
    foreach ($f in @('summary.json', 'failed-tests.txt', 'junit.xml', 'nextest.log')) {
        $src = Join-Path $runDir $f
        if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src -Destination $dest -Force -ErrorAction Stop }
    }
    Write-Run "copied results to $dest"
} catch { Write-Run "could not copy results to $dest ($_); they stay in $runDir" }
Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
exit $code
