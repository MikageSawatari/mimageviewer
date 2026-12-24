# Behavioral regression suite using real Git/nextest and a disposable tiny crate.
# -AuditOnly tests the audit helper with a mock launcher; no Cargo is started.
# -LibPreflightOnly tests the library wrapper with mocks; no Cargo is started.
# No commits, application launches, normal profile data, or tool installations.
[CmdletBinding()]
param([switch] $Benchmark, [switch] $AuditOnly, [switch] $LibPreflightOnly)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'test-tools-common.ps1')
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if ($LibPreflightOnly) {
    & (Join-Path $PSScriptRoot 'test-lib-preflight.ps1')
    exit $LASTEXITCODE
}
function Test-MivViewerContextAudit {
    # Shadow the process launcher in this scope; no Cargo process can start.
    $calls = New-Object 'System.Collections.Generic.List[string]'
    $failStage = ''
    $throwStage = ''
    function Invoke-MivTool {
        param([string] $File, [string[]] $Arguments, [string] $RepoRoot)
        if ($File -ne 'cargo' -or $RepoRoot -ne 'audit-fixture') { throw 'Unexpected audit invocation' }
        $calls.Add(($Arguments -join ' '))
        if ($Arguments[0] -eq $throwStage) { throw 'mock start failure' }
        $code = if ($Arguments[0] -eq $failStage) { 37 } else { 0 }
        return [pscustomobject]@{ ExitCode = $code; StdOut = 'mock stdout'; StdErr = 'mock stderr' }
    }
    $output = @(Invoke-MivViewerContextAudit 'audit-fixture' 6>&1)
    $result = $output[-1]
    if ($result -ne 0 -or $output.Count -ne 2 -or $output[0].ToString() -ne '[viewer-context-audit] PASS: tests and source audit.' -or ($calls -join '|') -ne 'test --locked -p viewer_context_audit|run --locked -p viewer_context_audit') {
        throw '[test-test-tools] audit success commands/order changed'
    }
    foreach ($stage in @('test', 'run')) {
        $calls.Clear()
        $failStage = $stage
        $output = @(Invoke-MivViewerContextAudit 'audit-fixture' 6>&1)
        $result = $output[-1]
        $expectedCount = if ($stage -eq 'test') { 1 } else { 2 }
        if ($result -ne 37 -or $calls.Count -ne $expectedCount) { throw '[test-test-tools] audit continued after failure or hid its exit code' }
        $text = $output -join "`n"
        if (-not $text.Contains('mock stdout') -or -not $text.Contains('mock stderr') -or -not $text.Contains('[viewer-context-audit] FAIL:') -or $text.Contains('[viewer-context-audit] PASS:')) { throw '[test-test-tools] audit failure diagnostics were lost' }
    }
    $calls.Clear()
    $failStage = ''
    $throwStage = 'test'
    $output = @(Invoke-MivViewerContextAudit 'audit-fixture' 6>&1)
    if ($output[-1] -eq 0 -or $calls.Count -ne 1 -or -not ($output -join "`n").Contains('mock start failure')) { throw '[test-test-tools] audit start failure was accepted' }
    Write-Host '[test-test-tools] mocked viewer context audit: order, locked commands, one-line success, failures and launch error PASS'
}
Test-MivViewerContextAudit
if ($AuditOnly) { exit 0 }
& (Join-Path $PSScriptRoot 'test-lib-preflight.ps1')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& (Join-Path $PSScriptRoot 'test-setup-test-dlls.ps1')
$fixture = Join-Path $repo ('target/test-tools-regression-' + [guid]::NewGuid().ToString('N'))
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'src'))
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'tests'))
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'helper/src'))
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'viewer_context_audit/src'))
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture '.cargo'))
$utf8 = New-Object Text.UTF8Encoding($false)
function Write-Fixture { param([string] $Path, [string] $Text); [IO.File]::WriteAllText((Join-Path $fixture $Path), $Text, $utf8) }
function Assert-That { param([bool] $Condition, [string] $Message); if (-not $Condition) { throw "[test-test-tools] $Message" } }
function Run-Script {
    param([string] $Name, [string[]] $Arguments)
    $cmdArgs = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $PSScriptRoot $Name), '-RepoRoot', $fixture) + $Arguments
    $result = Invoke-MivTool 'powershell.exe' $cmdArgs $repo
    Write-Host "[test-test-tools] $Name $($Arguments -join ' '): exit $($result.ExitCode)"
    return $result
}
function Count-Runs { return @(Get-ChildItem (Join-Path $fixture 'target/test-lib-full/runs') -Directory -ErrorAction SilentlyContinue).Count }
# Test wrappers now require the same six vendor inputs as the real repository.
function New-FixtureFfmpegInputs {
    param([string] $Root)
    $directory = Join-Path $Root 'vendor/ffmpeg/bin'
    [void] [IO.Directory]::CreateDirectory($directory)
    foreach ($dll in @('avcodec-61.dll', 'avformat-61.dll', 'avutil-59.dll', 'avfilter-10.dll', 'swscale-8.dll', 'swresample-5.dll')) {
        [IO.File]::WriteAllText((Join-Path $directory $dll), 'fake FFmpeg input; tiny crate does not import it', $utf8)
    }
}
New-FixtureFfmpegInputs $fixture
Assert-That ((Get-MivTextHash 'abc') -eq 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad') 'SHA-256 known vector mismatch'
# Observe both flushed pipes before allowing the child to exit, then check capture.
$streamProbe = Join-Path $fixture 'target/stream-probe'
[void] [IO.Directory]::CreateDirectory($streamProbe)
$streamRelease = Join-Path $streamProbe 'release'
$streamChild = Join-Path $streamProbe 'child.ps1'
$streamRunner = Join-Path $streamProbe 'runner.ps1'
[IO.File]::WriteAllText($streamChild, @'
param([string] $Release)
[Console]::Out.Write("stdout before exit`n")
[Console]::Error.Write("SLOW stderr before exit`n")
[Console]::Out.Write('stdout partial')
[Console]::Error.Write('stderr partial')
while (-not [IO.File]::Exists($Release)) { Start-Sleep -Milliseconds 10 }
[Console]::Out.WriteLine('stdout terminal')
[Console]::Error.WriteLine('stderr terminal')
exit 7
'@, $utf8)
$commonPath = (Join-Path $PSScriptRoot 'test-tools-common.ps1').Replace("'", "''")
[IO.File]::WriteAllText($streamRunner, @"
param([string] `$Directory, [string] `$RepoRoot)
. '$commonPath'
`$result = Invoke-MivTool 'powershell.exe' @('-NoProfile', '-NonInteractive', '-File', (Join-Path `$Directory 'child.ps1'), '-Release', (Join-Path `$Directory 'release')) `$RepoRoot -LogDirectory `$Directory
[IO.File]::WriteAllText((Join-Path `$Directory 'result.json'), (`$result | ConvertTo-Json))
"@, $utf8)
$streamArgs = @('-NoProfile', '-NonInteractive', '-File', $streamRunner, '-Directory', $streamProbe, '-RepoRoot', $repo)
$streamProcess = Start-Process -FilePath 'powershell.exe' -ArgumentList (($streamArgs | ForEach-Object { ConvertTo-MivNativeArgument $_ }) -join ' ') -WindowStyle Hidden -PassThru
try {
    $streamDeadline = [DateTime]::UtcNow.AddSeconds(20)
    do {
        $visible = $true
        foreach ($name in @('stdout', 'stderr')) {
            $path = Join-Path $streamProbe ($name + '.log')
            if (-not [IO.File]::Exists($path)) { $visible = $false; continue }
            $reader = New-Object IO.StreamReader([IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite))
            try {
                $text = $reader.ReadToEnd()
                if (-not $text.Contains($name + ' before exit') -or -not $text.Contains($name + ' partial')) { $visible = $false }
                if ($name -eq 'stderr' -and -not $text.Contains("SLOW stderr before exit`n")) { $visible = $false }
            }
            finally { $reader.Dispose() }
        }
        if ($visible) { break }
        Assert-That (-not $streamProcess.HasExited) 'stream runner exited before releasing the child'
        Assert-That ([DateTime]::UtcNow -lt $streamDeadline) 'both pipes were not flushed while the child was running'
        Start-Sleep -Milliseconds 10
    } while ($true)
    Assert-That (-not $streamProcess.HasExited) 'streamed logs were only available after exit'
} finally {
    [IO.File]::WriteAllText($streamRelease, 'release')
    Assert-That ($streamProcess.WaitForExit(20000)) 'stream runner did not finish after release'
    $streamProcess.Dispose()
}
$streamResult = ConvertFrom-Json ([IO.File]::ReadAllText((Join-Path $streamProbe 'result.json')))
Assert-That ($streamResult.ExitCode -eq 7) 'streaming changed the child exit code'
Assert-That ($streamResult.StdOut -ceq "stdout before exit`nstdout partialstdout terminal`r`n") 'streaming changed captured stdout'
Assert-That ($streamResult.StdErr -ceq "SLOW stderr before exit`nstderr partialstderr terminal`r`n") 'streaming changed captured stderr'
foreach ($name in @('StdOut', 'StdErr')) {
    Assert-That ([IO.File]::ReadAllText((Join-Path $streamProbe ($name.ToLowerInvariant() + '.log'))) -eq $streamResult.$name) "streamed $name differs from captured output"
}
Write-Host '[test-test-tools] concurrent stdout/stderr: pre-exit flush, capture and exit code PASS'
# Compare the streaming path with the original ReadToEndAsync path and explicit
# expected strings. Separate pipes preserve their own order, not a merged order.
$outputCases = @(
    @{ Name = 'unterminated'; Script = "[Console]::Out.Write('out'); [Console]::Error.Write('err')"; StdOut = 'out'; StdErr = 'err' },
    @{ Name = 'lf'; Script = '[Console]::Out.Write("out-1`nout-2`n"); [Console]::Error.Write("err-1`nerr-2`n")'; StdOut = "out-1`nout-2`n"; StdErr = "err-1`nerr-2`n" },
    @{ Name = 'crlf'; Script = '[Console]::Out.Write("out-1`r`nout-2`r`n"); [Console]::Error.Write("err-1`r`nerr-2`r`n")'; StdOut = "out-1`r`nout-2`r`n"; StdErr = "err-1`r`nerr-2`r`n" },
    @{ Name = 'alternating'; Script = '[Console]::Out.Write("out-1`n"); [Console]::Error.Write("err-1`r`n"); [Console]::Out.Write("out-2`r`n"); [Console]::Error.Write("err-2`n"); [Console]::Out.Write("out-3"); [Console]::Error.Write("err-3")'; StdOut = "out-1`nout-2`r`nout-3"; StdErr = "err-1`r`nerr-2`nerr-3" },
    @{ Name = 'multi-buffer'; Script = '$out = ("x" * 4095) + [char]0x8A66 + "`n"; $err = ("y" * 4095) + [char]0x9A13 + "`r`n"; foreach ($i in 1..20) { [Console]::Out.Write($out); [Console]::Error.Write($err) }; [Console]::Out.Write("tail"); [Console]::Error.Write("tail")'; StdOut = (((('x' * 4095) + [char]0x8A66 + "`n") * 20) + 'tail'); StdErr = (((('y' * 4095) + [char]0x9A13 + "`r`n") * 20) + 'tail') }
)
foreach ($case in $outputCases) {
    $directory = Join-Path $streamProbe $case.Name
    [void] [IO.Directory]::CreateDirectory($directory)
    $child = Join-Path $directory 'child.ps1'
    [IO.File]::WriteAllText($child, "[Console]::OutputEncoding = New-Object Text.UTF8Encoding(`$false)`n" + $case.Script + "`nexit 7`n", $utf8)
    $childArgs = @('-NoProfile', '-NonInteractive', '-File', $child)
    $original = Invoke-MivTool 'powershell.exe' $childArgs $repo
    $streamed = Invoke-MivTool 'powershell.exe' $childArgs $repo -LogDirectory $directory
    Assert-That ($original.ExitCode -eq 7 -and $streamed.ExitCode -eq $original.ExitCode) "$($case.Name): exit code differs"
    foreach ($name in @('StdOut', 'StdErr')) {
        $log = [IO.File]::ReadAllText((Join-Path $directory ($name.ToLowerInvariant() + '.log')))
        Assert-That ($original.$name -ceq $case[$name]) "$($case.Name): original $name differs from expected output"
        Assert-That ($streamed.$name -ceq $original.$name) "$($case.Name): streamed $name differs from ReadToEndAsync"
        Assert-That ($log -ceq $original.$name) "$($case.Name): logged $name differs from ReadToEndAsync"
    }
    Write-Host "[test-test-tools] exact output $($case.Name): ReadToEndAsync, streaming and disk PASS"
}
$caseFeatures = @(Get-MivFeatureArguments @('extra', 'EXTRA', 'extra'))
Assert-That (($caseFeatures -join ' ') -eq '--features EXTRA,extra') 'case-sensitive Cargo features were merged'
# Every TOML spelling of the Cargo env table must yield its names, or refuse reuse.
$envProbe = Join-Path $fixture 'env-probe'
[void] [IO.Directory]::CreateDirectory((Join-Path $envProbe '.cargo'))
$envProbeConfig = Join-Path $envProbe '.cargo/config.toml'
foreach ($spelling in @(
    "[env]`nPROBE_NAME = `"1`"", "[`"env`"]`nPROBE_NAME = `"1`"", "[ 'env' ]`n'PROBE_NAME' = `"1`"",
    "[env.PROBE_NAME]`nvalue = `"1`"", "[`"env`".PROBE_NAME]`nvalue = `"1`"", "[ env . `"PROBE_NAME`" ]`nvalue = `"1`"")) {
    [IO.File]::WriteAllText($envProbeConfig, $spelling + "`n", $utf8)
    $probeNames = @(Get-MivCargoEnvironmentNames $envProbe)
    Assert-That ($probeNames -contains 'PROBE_NAME') "Cargo env spelling was not collected: $spelling"
}
$escapedEnv = '"' + [char]92 + 'u0065nv"'
foreach ($unsupported in @("env = { PROBE_NAME = `"1`" }", "env.PROBE_NAME = `"1`"", "`"env`".PROBE_NAME = `"1`"",
    "[$escapedEnv]`nPROBE_NAME = `"1`"", "[$escapedEnv.PROBE_NAME]`nvalue = `"1`"", "$escapedEnv.PROBE_NAME = `"1`"")) {
    [IO.File]::WriteAllText($envProbeConfig, $unsupported + "`n", $utf8)
    $refused = $false
    try { [void] @(Get-MivCargoEnvironmentNames $envProbe) } catch { $refused = $true }
    Assert-That $refused "unsupported Cargo env syntax was silently ignored: $unsupported"
}
[IO.Directory]::Delete($envProbe, $true)
Write-Fixture 'Cargo.toml' @'
[package]
name = "mimageviewer"
version = "0.0.0"
edition = "2021"
autotests = false
[[test]]
name = "integration"
path = "tests/integration.rs"
[workspace]
members = ["helper", "viewer_context_audit"]
[features]
extra = []
'@
Write-Fixture 'src/lib.rs' @'
mod foo;
#[test] fn root_ok() { assert!(std::env::var("TEST_EXTERNAL_FAILURE").is_err()); assert_eq!(2 + 2, 4); }
#[test] #[ignore = "manual fixture sentinel"] fn manual() { panic!("must stay ignored"); }
#[cfg(feature = "extra")] #[test] fn extra() { assert!(true); }
'@
$foo = @'
#[test] fn alpha() { assert_eq!(1 + 1, 2); }
#[test] fn beta() { assert_eq!(3 + 3, 6); }
'@
Write-Fixture 'src/foo.rs' $foo
Write-Fixture 'tests/integration.rs' 'mod sample;'
Write-Fixture 'tests/sample.rs' '#[test] fn integration() { assert_eq!(4 + 4, 8); }'
Write-Fixture 'helper/Cargo.toml' "[package]`nname = `"miv-test-helper`"`nversion = `"0.0.0`"`nedition = `"2021`"`n"
Write-Fixture 'helper/src/lib.rs' '#[test] fn helper() { assert_eq!(5 + 5, 10); }'
Write-Fixture 'viewer_context_audit/Cargo.toml' "[package]`nname = `"viewer_context_audit`"`nversion = `"0.0.0`"`nedition = `"2021`"`n"
Write-Fixture 'viewer_context_audit/src/main.rs' 'fn main() { if std::env::var("MIV_AUDIT_FIXTURE_FAIL").is_ok() { std::process::exit(37); } }'
Write-Fixture '.gitignore' "target/`nvendor/`nhtdocs/mimageviewer/manual/ignored.html`n"
Write-Fixture '.cargo/config.toml' @'
[env]
FFMPEG_DIR = { value = "unused-fixture-directory" }
LIBSQLITE3_FLAGS = "SQLITE_MAX_ATTACHED=20"
"TEST_CONFIG_ENV" = "default"
[env.TEST_CONFIG_TABLE_ENV]
value = "default"
'@
[void] (Invoke-MivGit $fixture @('init', '-q'))
[void] (Invoke-MivGit $fixture @('add', '--', '.gitignore', 'Cargo.toml', 'src', 'tests', 'helper'))
$lock = Invoke-MivTool 'cargo' @('generate-lockfile', '--offline') $fixture
Assert-That ($lock.ExitCode -eq 0) 'cannot prepare fixture lockfile'
$index = Join-Path $fixture '.git/index'
$indexBefore = (Get-FileHash -LiteralPath $index).Hash
$id1 = Get-MivSourceId $fixture
Write-Fixture 'src/foo.rs' ($foo + "`n// unstaged change`n")
Assert-That ((Get-MivSourceId $fixture) -ne $id1) 'unstaged contents were not detected'
[void] (Invoke-MivGit $fixture @('add', '--', 'src/foo.rs'))
$stagedId = Get-MivSourceId $fixture
Write-Fixture 'src/foo.rs' $foo
Assert-That ((Get-MivSourceId $fixture) -ne $stagedId) 'worktree contents behind a staged edit were not detected'
Assert-That ((Get-MivSourceId $fixture) -eq $id1) 'fingerprint depends on staging instead of tested bytes'
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'htdocs/mimageviewer/manual'))
Write-Fixture 'htdocs/mimageviewer/manual/index.html' '<main class="content"><h1>Help</h1></main>'
$manualSourceId = Get-MivSourceId $fixture
Write-Fixture 'htdocs/mimageviewer/manual/index.html' '<main class="content"><h1>Updated help</h1></main>'
Assert-That ((Get-MivSourceId $fixture) -ne $manualSourceId) 'bundled help did not invalidate the success receipt'
Remove-Item -LiteralPath (Join-Path $fixture 'htdocs/mimageviewer/manual/index.html')
Write-Fixture 'htdocs/mimageviewer/manual/ignored.html' '<main class="content"><h1>Ignored help input</h1></main>'
Assert-That ((Get-MivSourceId $fixture) -ne $id1) 'ignored bundled help did not invalidate the success receipt'
Remove-Item -LiteralPath (Join-Path $fixture 'htdocs/mimageviewer/manual/ignored.html')
[void] (Invoke-MivGit $fixture @('add', '--', 'src/foo.rs'))
$indexBefore = (Get-FileHash -LiteralPath $index).Hash
$unicodeName = 'src/' + [char]0x8A66 + [char]0x9A13 + '.rs'
Write-Fixture $unicodeName '// untracked Unicode path'
Assert-That ((Get-MivSourceId $fixture) -ne $id1) 'untracked Unicode input was not detected'
Remove-Item -LiteralPath (Join-Path $fixture $unicodeName)
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'vendor/raw-samples'))
Write-Fixture 'vendor/raw-samples/input.raw' 'fixture-v1'
$rawId = Get-MivSourceId $fixture
Write-Fixture 'vendor/raw-samples/input.raw' 'fixture-v2'
Assert-That ((Get-MivSourceId $fixture) -ne $rawId) 'ignored real fixture was not detected'
# A cloned reference repository under an ignored fixture dir is listed by git as one
# directory entry; its files (not its .git) must be fingerprinted.
$nestedRoot = Join-Path $fixture 'vendor/nested-ref'
[void] [IO.Directory]::CreateDirectory((Join-Path $nestedRoot 'sub'))
[void] (Invoke-MivGit $nestedRoot @('init', '-q'))
Write-Fixture 'vendor/nested-ref/sub/data.txt' 'nested-v1'
$nestedId = Get-MivSourceId $fixture
Write-Fixture 'vendor/nested-ref/sub/data.txt' 'nested-v2'
Assert-That ((Get-MivSourceId $fixture) -ne $nestedId) 'file inside a nested repository was not detected'
$nestedId = Get-MivSourceId $fixture
Write-Fixture 'vendor/nested-ref/.git/description' 'git metadata only'
Assert-That ((Get-MivSourceId $fixture) -eq $nestedId) 'nested .git metadata changed the source identity'
[void] [IO.Directory]::CreateDirectory((Join-Path $nestedRoot 'sub/__pycache__'))
Write-Fixture 'vendor/nested-ref/sub/__pycache__/mod.pyc' 'generated'
Assert-That ((Get-MivSourceId $fixture) -eq $nestedId) 'generated output inside a nested repository changed the source identity'
$linkCreated = $false
try {
    [void] (New-Item -ItemType SymbolicLink -Path (Join-Path $nestedRoot 'sub/link.txt') -Target (Join-Path $nestedRoot 'sub/data.txt') -ErrorAction Stop)
    $linkCreated = $true
} catch { Write-Host "[test-test-tools] file symlink not creatable here; skipped the nested file-link check" }
if ($linkCreated) {
    $linkRefused = $false
    try { [void] (Get-MivSourceId $fixture) } catch { $linkRefused = $true }
    Assert-That $linkRefused 'a file symlink inside a nested repository was followed'
    Remove-Item -LiteralPath (Join-Path $nestedRoot 'sub/link.txt') -Force
}
Assert-That ([IO.Path]::GetFullPath($nestedRoot).StartsWith($fixture + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) 'nested cleanup escaped disposable fixture'
Remove-Item -LiteralPath $nestedRoot -Recurse -Force
$beforeDelete = Get-MivSourceId $fixture
Remove-Item -LiteralPath (Join-Path $fixture 'src/foo.rs')
Assert-That ((Get-MivSourceId $fixture) -ne $beforeDelete) 'tracked deletion was not detected'
Write-Fixture 'src/foo.rs' $foo
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'target'))
Write-Fixture 'target/generated.txt' 'must not invalidate'
$beforeOutput = Get-MivSourceId $fixture
Write-Fixture 'target/generated.txt' 'still must not invalidate'
Assert-That ((Get-MivSourceId $fixture) -eq $beforeOutput) 'target output invalidated source'
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'tests/snapshots'))
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'tests/target-fixture'))
Write-Fixture 'tests/snapshots/example.new.png' 'generated comparison output'
Assert-That ((Get-MivSourceId $fixture) -eq $beforeOutput) 'generated snapshot output invalidated source'
Write-Fixture 'tests/target-fixture/source.txt' 'real fixture, not a target directory'
Assert-That ((Get-MivSourceId $fixture) -ne $beforeOutput) 'a target-prefixed source fixture was excluded'
Assert-That ((Get-FileHash -LiteralPath $index).Hash -eq $indexBefore) 'source fingerprint changed the index'

# Isolate stat-cache transitions from the source/routing fixture above.
$statRoot = Join-Path $fixture 'target/stat-cache-probe'
[void] [IO.Directory]::CreateDirectory($statRoot)
[void] (Invoke-MivGit $statRoot @('init', '-q'))
[IO.File]::WriteAllText((Join-Path $statRoot '.gitignore'), "target/`n", $utf8)
$statFile = Join-Path $statRoot ('input-' + [char]0x8A66 + '.txt')
$statCachePath = Join-Path $statRoot 'target/test-lib-full/source-hashes-v1.tsv'
$statRelative = [IO.Path]::GetFileName($statFile)
$oldTime = [DateTime]::UtcNow.AddDays(-1)
[IO.File]::WriteAllText($statFile, 'first', $utf8)
[IO.File]::SetLastWriteTimeUtc($statFile, $oldTime)
[IO.File]::SetCreationTimeUtc($statFile, $oldTime.AddDays(-1))
$statId = Get-MivSourceId $statRoot -NoCache
Assert-That ((Get-MivSourceId $statRoot) -eq $statId) 'cold cache changed source identity'
Assert-That ((Get-MivSourceId $statRoot) -eq $statId) 'warm cache changed source identity'
$locked = [IO.File]::Open($statFile, 'Open', 'ReadWrite', 'None')
try {
    Assert-That ((Get-MivSourceId $statRoot) -eq $statId) 'warm hit read unchanged file contents'
    $forceRead = $false
    try { [void] (Get-MivSourceId $statRoot -ForceHash) } catch { $forceRead = $true }
    Assert-That $forceRead 'ForceHash reused cached contents'
} finally { $locked.Dispose() }
[IO.File]::WriteAllText($statFile, 'changed-size', $utf8)
$sizeId = Get-MivSourceId $statRoot
Assert-That ($sizeId -ne $statId -and $sizeId -eq (Get-MivSourceId $statRoot -NoCache)) 'content/size change was not detected'
# Restore a timestamp older than the observation; size must still invalidate it.
[IO.File]::SetLastWriteTimeUtc($statFile, $oldTime)
[void] (Get-MivSourceId $statRoot)
[IO.File]::WriteAllText($statFile, 'another-size-change', $utf8)
[IO.File]::SetLastWriteTimeUtc($statFile, $oldTime)
$restoredId = Get-MivSourceId $statRoot
Assert-That ($restoredId -ne $sizeId -and $restoredId -eq (Get-MivSourceId $statRoot -NoCache)) 'size change with restored old mtime was not detected'
# Poison only the cached digest to prove a creation-time-only change rehashes.
$statEntries = Read-MivSourceHashCache $statCachePath $statRoot
$statEntries[$statRelative][3] = 'A' * 64
Write-MivSourceHashCache $statCachePath $statRoot $statEntries
[IO.File]::SetCreationTimeUtc($statFile, $oldTime.AddDays(-2))
Assert-That ((Get-MivSourceId $statRoot) -eq $restoredId) 'creation-time-only change reused a stale hash'
Assert-That ((Read-MivSourceHashCache $statCachePath $statRoot)[$statRelative][3] -ne ('A' * 64)) 'creation time did not refresh the cache entry'
# An entry recorded at mtime is racy, even if all three stat values still match.
[IO.File]::SetLastWriteTimeUtc($statFile, [DateTime]::UtcNow)
[void] (Get-MivSourceId $statRoot)
[IO.File]::WriteAllText($statFile, 'same-length-change!', $utf8)
$racyEntries = Read-MivSourceHashCache $statCachePath $statRoot
Assert-That (([IO.FileInfo] $statFile).Length -eq $racyEntries[$statRelative][0]) 'racy fixture changed file size'
[IO.File]::SetLastWriteTimeUtc($statFile, [DateTime]::new($racyEntries[$statRelative][1], [DateTimeKind]::Utc))
$racyId = Get-MivSourceId $statRoot
Assert-That ($racyId -ne $restoredId -and $racyId -eq (Get-MivSourceId $statRoot -NoCache)) 'racy same-size update was not rehashed'
# Re-reading a racy entry must not promote it to a trusted old observation.
$racyEntries = Read-MivSourceHashCache $statCachePath $statRoot
$racyEntries[$statRelative][3] = 'B' * 64
Write-MivSourceHashCache $statCachePath $statRoot $racyEntries
Assert-That ((Get-MivSourceId $statRoot) -eq $racyId) 'racy entry became trusted after reuse'
# Force also repairs deliberate same-stat edits outside the detection contract.
[IO.File]::SetLastWriteTimeUtc($statFile, $oldTime)
[void] (Get-MivSourceId $statRoot)
$creationBefore = [IO.File]::GetCreationTimeUtc($statFile)
[IO.File]::WriteAllText($statFile, 'same-length-edited!', $utf8)
[IO.File]::SetLastWriteTimeUtc($statFile, $oldTime)
[IO.File]::SetCreationTimeUtc($statFile, $creationBefore)
Assert-That ((Get-MivSourceId $statRoot) -eq $racyId) 'same-stat fixture did not exercise a cache hit'
$forceId = Get-MivSourceId $statRoot -ForceHash
Assert-That ($forceId -ne $racyId -and $forceId -eq (Get-MivSourceId $statRoot -NoCache)) 'ForceHash did not repair a same-stat edit'
foreach ($broken in @('corrupt', "miv-stat-cache-v2 $(Get-MivTextHash $statRoot)`ntruncated`n")) {
    [IO.File]::WriteAllText($statCachePath, $broken, $utf8)
    $cacheWarnings = @()
    $brokenId = Get-MivSourceId $statRoot -WarningVariable cacheWarnings -WarningAction SilentlyContinue
    Assert-That ($brokenId -eq $forceId -and $cacheWarnings.Count -gt 0) 'broken cache did not warn and hash correctly'
}
# A well-formed row whose digest differs by one hex digit must not be trusted.
[void] (Get-MivSourceId $statRoot -ForceHash)
$cacheLines = [IO.File]::ReadAllLines($statCachePath, [Text.Encoding]::UTF8)
$rowFields = $cacheLines[1].Split([char]9)
$rowFields[4] = $(if ($rowFields[4][0] -eq 'A') { 'B' } else { 'A' }) + $rowFields[4].Substring(1)
$cacheLines[1] = $rowFields -join "`t"
[IO.File]::WriteAllText($statCachePath, (($cacheLines -join "`n") + "`n"), $utf8)
$cacheWarnings = @()
$alteredId = Get-MivSourceId $statRoot -WarningVariable cacheWarnings -WarningAction SilentlyContinue
Assert-That ($alteredId -eq $forceId -and $cacheWarnings.Count -gt 0) 'an altered but well-formed cache row was trusted'
# A locked cache also fails closed on both reading and writing.
[void] (Get-MivSourceId $statRoot -ForceHash)
$locked = [IO.File]::Open($statCachePath, 'Open', 'ReadWrite', 'None')
try {
    foreach ($forceHash in @($false, $true)) {
        $cacheWarnings = @()
        $lockedId = Get-MivSourceId $statRoot -ForceHash:$forceHash -WarningVariable cacheWarnings -WarningAction SilentlyContinue
        Assert-That ($lockedId -eq $forceId -and $cacheWarnings.Count -gt 0) 'cache I/O failure did not warn and hash correctly'
    }
} finally { $locked.Dispose() }
Write-Host '[test-test-tools] stat cache: identity, warm read avoidance, size/mtime/creation/racy changes, ForceHash, corruption and I/O failures PASS'

# Planning must not stage DLLs; execution must stop before nextest on missing input.
$missingVendor = Join-Path $fixture 'vendor/ffmpeg/bin/avcodec-61.dll'
$vendorContent = [IO.File]::ReadAllText($missingVendor)
[IO.File]::Delete($missingVendor)
try {
    $planOnly = Run-Script 'test-focused.ps1' @('-Path', 'src/foo.rs', '-PlanOnly')
    Assert-That ($planOnly.ExitCode -eq 0 -and $planOnly.StdOut.Contains('Plan only')) 'PlanOnly tried to stage DLLs'
    $missingFocused = Run-Script 'test-focused.ps1' @('-Path', 'src/foo.rs')
    Assert-That ($missingFocused.ExitCode -ne 0 -and $missingFocused.StdOut.Contains('bash scripts/setup-ffmpeg.sh')) 'focused tests ignored missing DLL inputs'
    $missingFull = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
    Assert-That ($missingFull.ExitCode -ne 0 -and $missingFull.StdErr.Contains('setup-ffmpeg.sh')) 'full library tests swallowed the DLL staging error'
    Assert-That ((Count-Runs) -eq 0) 'missing DLLs started nextest'
} finally { [IO.File]::WriteAllText($missingVendor, $vendorContent, $utf8) }

$run1 = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
Assert-That ($run1.ExitCode -eq 0 -and $run1.StdOut.Contains('MISS')) "initial miss failed: $($run1.StdOut) $($run1.StdErr)"
$count1 = Count-Runs
$run2 = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
Assert-That ($run2.ExitCode -eq 0 -and $run2.StdOut.Contains('HIT') -and (Count-Runs) -eq $count1) "hit ran tests: $($run2.StdOut)"
Assert-That ($run2.StdOut.IndexOf('[viewer-context-audit] PASS:') -ge 0 -and $run2.StdOut.IndexOf('[viewer-context-audit] PASS:') -lt $run2.StdOut.IndexOf('[test-lib-full] HIT:')) 'library HIT bypassed the audit'
$auditReceiptsBefore = @(Get-ChildItem (Join-Path $fixture 'target/test-lib-full') -File -Filter '*.json').Count
$auditFailBefore = [Environment]::GetEnvironmentVariable('MIV_AUDIT_FIXTURE_FAIL', 'Process')
try {
    $env:MIV_AUDIT_FIXTURE_FAIL = '1'
    $auditFullFailure = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
    Assert-That ($auditFullFailure.ExitCode -ne 0 -and $auditFullFailure.StdOut.Contains('[viewer-context-audit] FAIL:') -and -not $auditFullFailure.StdOut.Contains('[test-lib-full] HIT:') -and (Count-Runs) -eq $count1) 'audit failure reused a library receipt or started nextest'
    Assert-That (@(Get-ChildItem (Join-Path $fixture 'target/test-lib-full') -File -Filter '*.json').Count -eq $auditReceiptsBefore) 'audit failure wrote a success receipt'
    foreach ($auditPath in @('src/foo.rs', 'src/app/tests.rs')) {
        $auditFocusedFailure = Run-Script 'test-focused.ps1' @('-Path', $auditPath)
        Assert-That ($auditFocusedFailure.ExitCode -eq 5 -and $auditFocusedFailure.StdOut.Contains('[viewer-context-audit] FAIL:')) "focused audit failure was not distinct: $auditPath"
        $auditPlan = Run-Script 'test-focused.ps1' @('-Path', $auditPath, '-PlanOnly')
        $planExit = if ($auditPath -eq 'src/foo.rs') { 0 } else { 2 }
        Assert-That ($auditPlan.ExitCode -eq $planExit -and $auditPlan.StdOut.Contains('Audit plan:') -and -not $auditPlan.StdOut.Contains('[viewer-context-audit]')) 'PlanOnly ran the audit'
    }
    $emptyPlan = Get-MivFocusedPlan $fixture @()
    Assert-That ($emptyPlan.Entries.Count -eq 0 -and $emptyPlan.BroadPaths.Count -eq 0) 'empty selection planned an audit target'
} finally { [Environment]::SetEnvironmentVariable('MIV_AUDIT_FIXTURE_FAIL', $auditFailBefore, 'Process') }
# Config-declared variables must be discovered, not just a hardcoded allowlist.
foreach ($probe in @(
    @('LIBSQLITE3_FLAGS', 'SQLITE_MAX_ATTACHED=21'), @('FFMPEG_DIR', 'other-fixture-directory'),
    @('TEST_CONFIG_ENV', 'changed'), @('TEST_CONFIG_TABLE_ENV', 'changed'),
    @('RUSTFLAGS', '--cfg=miv_tool_probe'), @('RUSTDOCFLAGS', '--cfg=miv_tool_probe'),
    @('CARGO_BUILD_JOBS', '1'), @('LIBCLANG_PATH', 'unused-fixture-clang'),
    @('MIV_TOOL_PROBE', 'changed'), @('MIMV_TOOL_PROBE', 'changed')
)) {
    $name = $probe[0]
    $before = [Environment]::GetEnvironmentVariable($name)
    $environmentBefore = Get-MivEnvironmentId $fixture
    $runsBefore = Count-Runs
    try {
        [Environment]::SetEnvironmentVariable($name, $probe[1])
        Assert-That ((Get-MivEnvironmentId $fixture) -ne $environmentBefore) "environment ID omitted $name"
        $envMiss = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
        Assert-That ($envMiss.ExitCode -eq 0 -and $envMiss.StdOut.Contains('MISS') -and (Count-Runs) -eq ($runsBefore + 1)) "environment change did not rerun: $name $($envMiss.StdOut)"
        $envHit = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
        Assert-That ($envHit.ExitCode -eq 0 -and $envHit.StdOut.Contains('HIT') -and (Count-Runs) -eq ($runsBefore + 1)) "environment state was not reusable: $name"
    } finally { [Environment]::SetEnvironmentVariable($name, $before) }
}
# Legacy deps DLLs are still runtime inputs even though staging now targets
# the base profile directory. This tiny crate does not import these fake DLLs.
$nativeDlls = @('avcodec-61.dll', 'avfilter-10.dll', 'avformat-61.dll', 'avutil-59.dll', 'swresample-5.dll', 'swscale-8.dll')
# Cargo 1.100's build-dir layout no longer creates target/debug/deps.
[void] [IO.Directory]::CreateDirectory((Join-Path $fixture 'target/debug/deps'))
foreach ($dll in $nativeDlls) { Write-Fixture "target/debug/deps/$dll" 'native-fixture-v1' }
$dllBaseline = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
Assert-That ($dllBaseline.ExitCode -eq 0 -and $dllBaseline.StdOut.Contains('MISS')) 'DLL additions did not invalidate receipt'
foreach ($dll in $nativeDlls) {
    $runsBefore = Count-Runs
    Write-Fixture "target/debug/deps/$dll" 'native-fixture-v2'
    $dllSwap = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
    Assert-That ($dllSwap.ExitCode -eq 0 -and $dllSwap.StdOut.Contains('MISS') -and (Count-Runs) -eq ($runsBefore + 1)) "DLL replacement did not rerun: $dll"
    Remove-Item -LiteralPath (Join-Path $fixture "target/debug/deps/$dll")
    $dllRemoved = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
    Assert-That ($dllRemoved.ExitCode -eq 0 -and $dllRemoved.StdOut.Contains('MISS') -and (Count-Runs) -eq ($runsBefore + 2)) "DLL removal did not rerun: $dll"
    # Keep each next state distinct from every earlier successful receipt.
    Write-Fixture "target/debug/deps/$dll" 'native-fixture-v3'
}
$count1 = Count-Runs
Write-Fixture 'src/foo.rs' ($foo + "`n// source invalidates receipt`n")
$run3 = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
Assert-That ($run3.ExitCode -eq 0 -and $run3.StdOut.Contains('MISS') -and (Count-Runs) -eq ($count1 + 1)) "dirty source did not rerun: $($run3.StdOut)"
$forced = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3', '-Force')
Assert-That ($forced.ExitCode -eq 0 -and $forced.StdOut.Contains('MISS')) 'Force did not run tests'
# Exercise the public -Force route with an edit outside the stat contract.
$forceFile = Join-Path $fixture 'vendor/raw-samples/input.raw'
[IO.File]::SetLastWriteTimeUtc($forceFile, $oldTime)
$forceBaseline = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
Assert-That ($forceBaseline.ExitCode -eq 0) 'cannot prepare same-stat Force fixture'
$forceSourceBefore = Get-MivSourceId $fixture
$forceCreated = [IO.File]::GetCreationTimeUtc($forceFile)
Write-Fixture 'vendor/raw-samples/input.raw' 'fixture-v3'
[IO.File]::SetLastWriteTimeUtc($forceFile, $oldTime)
[IO.File]::SetCreationTimeUtc($forceFile, $forceCreated)
$sameStatHit = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
Assert-That ($sameStatHit.ExitCode -eq 0 -and $sameStatHit.StdOut.Contains('HIT') -and $sameStatHit.StdOut.Contains("source=$forceSourceBefore")) 'same-stat edit did not exercise a ledger hit'
$forceSourceAfter = Get-MivSourceId $fixture -NoCache
$sameStatForced = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3', '-Force')
Assert-That ($forceSourceAfter -ne $forceSourceBefore -and $sameStatForced.ExitCode -eq 0 -and $sameStatForced.StdOut.Contains('MISS') -and $sameStatForced.StdOut.Contains("source=$forceSourceAfter")) 'public Force did not rehash same-stat input'
$externalBefore = [Environment]::GetEnvironmentVariable('TEST_EXTERNAL_FAILURE')
try {
    # Model an external condition, deliberately outside the documented hash.
    $env:TEST_EXTERNAL_FAILURE = '1'
    $forcedFailure = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3', '-Force')
    Assert-That ($forcedFailure.ExitCode -ne 0) 'forced failure was accepted'
    $afterForcedFailure = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
    Assert-That ($afterForcedFailure.ExitCode -ne 0 -and $afterForcedFailure.StdOut.Contains('MISS')) 'older success survived a failed forced rerun'
} finally { [Environment]::SetEnvironmentVariable('TEST_EXTERNAL_FAILURE', $externalBefore) }
$recover = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '3')
Assert-That ($recover.ExitCode -eq 0 -and $recover.StdOut.Contains('MISS')) 'normal success after an external failure was not re-recorded'
$features = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '4', '-Features', 'extra')
Assert-That ($features.ExitCode -eq 0 -and $features.StdOut.Contains('4 passed')) "feature selection failed: $($features.StdOut)"
$short = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '99')
Assert-That ($short.ExitCode -ne 0) 'minimum executed-count guard accepted a short suite'
$receipts = @(Get-ChildItem (Join-Path $fixture 'target/test-lib-full') -File -Filter '*.json')
$receiptCount = $receipts.Count
Write-Fixture 'src/foo.rs' '#[test] fn intentional_failure() { panic!("fixture failure"); }'
$failed = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '1')
Assert-That ($failed.ExitCode -ne 0) 'failed suite returned success'
$failedAgain = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '1')
Assert-That ($failedAgain.ExitCode -ne 0 -and $failedAgain.StdOut.Contains('MISS')) 'failed result was reused'
Assert-That (@(Get-ChildItem (Join-Path $fixture 'target/test-lib-full') -File -Filter '*.json').Count -eq $receiptCount) 'failure wrote a success receipt'
$libOriginal = [IO.File]::ReadAllText((Join-Path $fixture 'src/lib.rs'))
Write-Fixture 'src/lib.rs' '#[test] #[ignore] fn only_ignored() { panic!("must not run"); }'
$zeroFull = Run-Script 'test-lib-full.ps1' @('-MinimumTests', '1')
Assert-That ($zeroFull.ExitCode -eq 4) 'zero-test full suite was accepted'
Write-Fixture 'src/lib.rs' $libOriginal
Write-Fixture 'src/foo.rs' $foo

$focused = Run-Script 'test-focused.ps1' @('-Path', 'src/foo.rs')
Assert-That ($focused.ExitCode -eq 0 -and $focused.StdOut.Contains('PASS: 2 tests')) "module filter failed: $($focused.StdOut)"
$integration = Run-Script 'test-focused.ps1' @('-Path', 'tests/sample.rs')
Assert-That ($integration.ExitCode -eq 0 -and $integration.StdOut.Contains('--test integration') -and $integration.StdOut.Contains('test(/^sample::/)') -and $integration.StdOut.Contains('PASS: 1 tests')) 'integration module selection failed'
$integrationPlan = Get-MivFocusedPlan $fixture @('tests/sample.rs')
Assert-That ($integrationPlan.BroadPaths.Count -eq 0 -and $integrationPlan.Entries.Count -eq 1 -and ($integrationPlan.Entries[0].Selection -join ' ') -eq '-p mimageviewer --test integration' -and $integrationPlan.Entries[0].Filter -eq 'test(/^sample::/)') 'integration module plan mismatch'
foreach ($sharedIntegrationPath in @('tests/integration.rs', 'tests/common/mod.rs', 'tests/support/ui_harness.rs', 'tests/snapshots/example.png')) {
    $sharedIntegrationPlan = Get-MivFocusedPlan $fixture @($sharedIntegrationPath)
    Assert-That ($sharedIntegrationPlan.Entries.Count -eq 0 -and $sharedIntegrationPlan.BroadPaths -contains $sharedIntegrationPath) "shared integration path was not broad: $sharedIntegrationPath"
}
$crate = Run-Script 'test-focused.ps1' @('-Path', 'helper/src/lib.rs')
Assert-That ($crate.ExitCode -eq 0 -and $crate.StdOut.Contains('-p miv-test-helper') -and $crate.StdOut.Contains('PASS: 1 tests')) "workspace crate selection failed: $($crate.StdOut)"
$manualPlan = Get-MivFocusedPlan $fixture @('htdocs/mimageviewer/manual/index.html', 'htdocs/mimageviewer/manual/sound/index.html')
Assert-That ($manualPlan.BroadPaths.Count -eq 0 -and $manualPlan.Entries.Count -eq 3 -and ($manualPlan.Entries[0].Selection -join ' ') -eq '-p mimageviewer-mcp' -and $manualPlan.Entries[0].Filter -eq 'all()') 'bundled manual did not select shared help consumers'
Assert-That (($manualPlan.Entries[1].Selection -join ' ') -eq '-p help-index --features help-index/build') 'bundled manual omitted extractor feature tests'
Assert-That (($manualPlan.Entries[2].Selection -join ' ') -eq '-p mimageviewer --lib' -and $manualPlan.Entries[2].Filter -match 'help_') 'bundled manual omitted core help tests'
$aliasPlan = Get-MivFocusedPlan $fixture @('crates/help-index/data/aliases-ja.json')
Assert-That ($aliasPlan.Entries.Count -eq 3) 'aliases omitted shared help consumers'
$zero = Run-Script 'test-focused.ps1' @('-Path', 'src/missing_module.rs')
Assert-That ($zero.ExitCode -eq 4) "zero-match did not return nextest exit 4: $($zero.StdOut) $($zero.StdErr)"
$broad = Run-Script 'test-focused.ps1' @('-Path', 'src/app/tests.rs')
Assert-That ($broad.ExitCode -eq 2 -and $broad.StdOut.Contains('test-lib-full.ps1') -and $broad.StdOut.Contains('[viewer-context-audit] PASS:')) 'cross-cutting tests did not audit before requiring a deliberate full/filter choice'
# Typing selection is additive. Broad/shared paths still require the same
# deliberate full/filter choice, even when a typing entry is available.
$typingFilter = 'test(/(^|::)typing_/)'
foreach ($typingPath in $script:MivTypingProductPaths) {
    $typingPlan = Get-MivFocusedPlan $fixture @($typingPath)
    $typingEntries = @($typingPlan.Entries | Where-Object { $_.Filter -eq $typingFilter })
    Assert-That ($typingEntries.Count -eq 1 -and ($typingEntries[0].Selection -join ' ') -eq '-p mimageviewer --lib') "typing selection missing: $typingPath"
}
$typingBroad = Get-MivFocusedPlan $fixture @('src/app.rs')
$typingFacet = Get-MivFocusedPlan $fixture @('src/app/facet_name_filter.rs', 'src/tags_db.rs')
Assert-That (@($typingFacet.Entries | Where-Object { $_.Filter -eq $typingFilter }).Count -eq 1) 'facet debounce/cache and tag DB must select typing exactly once'
$typingFacetOnly = Get-MivFocusedPlan $fixture @('src/app/facet_name_filter.rs')
Assert-That ($typingFacetOnly.Entries.Count -eq 1 -and $typingFacetOnly.Entries[0].Filter -eq $typingFilter) 'facet module without inline tests selected an empty per-file filter'
Assert-That ($typingBroad.BroadPaths -contains 'src/app.rs') 'typing selection weakened a broad path'
$typingBroadRun = Run-Script 'test-focused.ps1' @('-Path', 'src/app.rs', '-PlanOnly')
Assert-That ($typingBroadRun.ExitCode -eq 2) 'typing selection changed broad exit code'
$typingFamily = Get-MivFocusedPlan $fixture @('src/app/tests/typing/mod.rs', 'src/app/tests/typing/probes.rs')
Assert-That ($typingFamily.Entries.Count -eq 1 -and $typingFamily.Entries[0].Filter -eq $typingFilter) 'typing paths selected an empty per-file filter or duplicated the family'
$typingProbePath = 'src/typing_inventory_probe.rs'
foreach ($source in @(
    'crate::ime_focus::add_singleline(ui, draft, None, configure);',
    'ime_focus::show_singleline(ui, draft, None, configure);',
    'super::add_sized_singleline(ui, size, draft, None, configure);',
    "use crate::ime_focus::{add_singleline};`nadd_singleline(`nui, draft, None, configure);",
    'use crate::ime_focus::show_singleline as field; field(ui, draft, None, configure);'
)) {
    Write-Fixture $typingProbePath $source
    $typingPlan = Get-MivFocusedPlan $fixture @($typingProbePath, 'src/keymap.rs')
    Assert-That (@($typingPlan.Entries | Where-Object { $_.Filter -eq $typingFilter }).Count -eq 1) 'helper caller or alias did not select typing exactly once'
}
Write-Fixture $typingProbePath '// no helper call or import'
$typingNegative = Get-MivFocusedPlan $fixture @($typingProbePath)
Assert-That (@($typingNegative.Entries | Where-Object { $_.Filter -eq $typingFilter }).Count -eq 0) 'unrelated source selected typing'
[IO.File]::Delete((Join-Path $fixture $typingProbePath))
# Parse the exact regular-expression filterset with real nextest in the tiny
# fixture; no application crate or main workspace is built by this regression.
Write-Fixture $typingProbePath '#[test] fn typing_plan_probe() {}'
$typingLibPath = Join-Path $fixture 'src/lib.rs'
$typingLibBefore = [IO.File]::ReadAllText($typingLibPath, [Text.Encoding]::UTF8)
try {
    [IO.File]::AppendAllText($typingLibPath, "`nmod typing_inventory_probe;`n", $utf8)
    $typingRun = Run-Script 'test-focused.ps1' @('-Path', 'src/app/tests/typing/probes.rs')
    Assert-That ($typingRun.ExitCode -eq 0 -and $typingRun.StdOut.Contains('PASS: 1 tests')) 'typing regex filterset did not run the tiny fixture test'
} finally {
    [IO.File]::WriteAllText($typingLibPath, $typingLibBefore, $utf8)
    [IO.File]::Delete((Join-Path $fixture $typingProbePath))
}
# Dialog mappings are read from the real Rust inventory format, never duplicated
# as a second product-path table. Fixtures keep these checks independent of App.
$dialogDirectory = Join-Path $fixture 'src/app/tests/dialog_stability'
[void] [IO.Directory]::CreateDirectory($dialogDirectory)
$dialogSitesPath = Join-Path $dialogDirectory 'construction_sites.rs'
$dialogRootPath = Join-Path $dialogDirectory 'mod.rs'
$dialogRoot = "case_tests! {`n"
foreach ($dialogNumber in 0..16) { $dialogRoot += "    dialog_stability_shared_$dialogNumber => `"shared_$dialogNumber`",`n" }
$dialogRoot += "}`n"
[IO.File]::WriteAllText($dialogRootPath, $dialogRoot, $utf8)
$dialogSites = @'
const SITES: &[Site] = &[
    Site { file: "src/foo.rs", function: "draw", count: 1, cases: &["alpha"], reason: "" },
    Site { file: "src/ui_dialogs/example.rs", function: "draw", count: 1, cases: &["beta", "gamma"], reason: "" },
    Site { file: "src/ui_dialogs/example/reopen.rs", function: "draw", count: 1, cases: &["delta"], reason: "" },
    Site { file: "src/ui_dialogs/unavailable.rs", function: "draw", count: 1, cases: &[], reason: "GPU fixture is unavailable" },
    Site { file: "src/app.rs", function: "draw", count: 1, cases: &["alpha"], reason: "" },
    Site { file: "src/ui_dialogs/mod.rs", function: "draw_notice", count: 1, cases: &["migration"], reason: "" },
];
const CONTENT_FILES: &[ContentFile] = &[
    ContentFile { file: "src/anim_export_ui.rs", cases: &["alpha", "gamma"], reason: "shared content" },
];
'@
[IO.File]::WriteAllText($dialogSitesPath, $dialogSites, $utf8)
$dialogInventory = Read-MivDialogInventory $fixture
Assert-That ($dialogInventory.Rows.Count -eq 7 -and $dialogInventory.Stage1.Count -eq 17) 'dialog inventory did not read every row'
foreach ($sample in @(
    @{ Path = 'src/foo.rs'; Names = @('alpha') },
    @{ Path = 'src/ui_dialogs/example.rs'; Names = @('beta', 'gamma') },
    @{ Path = 'src/ui_dialogs/example/options.rs'; Names = @('beta', 'gamma') },
    @{ Path = 'src/ui_dialogs/example/reopen.rs'; Names = @('beta', 'delta', 'gamma') },
    @{ Path = 'src/anim_export_ui.rs'; Names = @('alpha', 'gamma') },
    @{ Path = 'src/unrelated.rs'; Names = @() },
    @{ Path = 'src/ui_dialogs/unavailable.rs'; Names = @() },
    @{ Path = 'src/ui_dialogs/example/unit_tests.rs'; Names = @() },
    @{ Path = 'src/ui_dialogs/example/tests.rs'; Names = @() },
    @{ Path = 'src/ui_dialogs/example/tests/nested.rs'; Names = @() }
)) {
    $names = @(Get-MivDialogCases $dialogInventory $sample.Path)
    Assert-That (($names -join '|') -ceq ($sample.Names -join '|')) "dialog mapping mismatch: $($sample.Path)"
}
foreach ($shared in @('mod.rs', 'modal_backdrop.rs', 'measured_footer.rs')) {
    $sharedCases = @(Get-MivDialogCases $dialogInventory ('src/ui_dialogs/' + $shared))
    $expected = if ($shared -eq 'mod.rs') { 18 } else { 17 }
    Assert-That ($sharedCases.Count -eq $expected) "shared dialog renderer lost stage 1 or its own construction: $shared"
    if ($shared -eq 'mod.rs') { Assert-That ($sharedCases -contains 'migration') 'shared mod early-return hid its own dialog' }
}
$sharedOwnPlan = Get-MivFocusedPlan $fixture @('src/ui_dialogs/mod.rs', 'src/ui_dialogs/modal_backdrop.rs')
Assert-That ($sharedOwnPlan.DialogCaseCount -eq 18) 'focused shared selection omitted a directly inventoried dialog or duplicated stage 1'
# Check the two external content-renderer omissions against the checked-in
# table as well as the synthetic CONTENT_FILES row above.
$productDialogInventory = Read-MivDialogInventory $repo
if ($null -ne $productDialogInventory) {
    $mangaCases = @(Get-MivDialogCases $productDialogInventory 'src/ui_mangajanai.rs')
    $helperCases = @(Get-MivDialogCases $productDialogInventory 'src/ui_helpers.rs')
    $moduleCases = @(Get-MivDialogCases $productDialogInventory 'src/ui_dialogs/mod.rs')
    Assert-That ($mangaCases -contains 'about' -and $mangaCases -contains 'preferences_manga_addon') 'external manga credits do not select their dialog bodies'
    Assert-That ($helperCases -contains 'stats' -and $helperCases -contains 'collection_reorder' -and $helperCases -contains 'preferences_video') 'external shared controls do not select their dialog bodies'
    Assert-That ($moduleCases -contains 'mouse_nav_migration_prompt') 'shared product mod omitted its own migration dialog'
}
$dialogSharedPlan = Get-MivFocusedPlan $fixture @('src/ui_dialogs/measured_footer.rs', 'src/ui_dialogs/modal_backdrop.rs', 'src/app/tests/dialog_stability/probe.rs')
Assert-That ($dialogSharedPlan.DialogCaseCount -eq 17 -and @($dialogSharedPlan.Entries | Where-Object { $_.Path -eq 'dialog construction inventory' }).Count -eq 1) 'shared stage 1 and harness selections did not form one deduplicated filter union'
$dialogPlan = Get-MivFocusedPlan $fixture @('src/foo.rs', 'src/ui_dialogs/example.rs', 'src/ui_dialogs/example/options.rs', 'src/anim_export_ui.rs')
Assert-That ($dialogPlan.DialogCaseCount -eq 3 -and @($dialogPlan.Entries | Where-Object { $_.Path -eq 'dialog construction inventory' }).Count -eq 1) 'dialog cases were not deduplicated across files'
Assert-That (@($dialogPlan.Entries | Where-Object { $_.Filter -eq 'test(~foo::)' }).Count -eq 1) 'dialog mapping replaced the existing module filter'
$dialogInventoryTests = @(
    @{ Module = 'construction'; Name = 'dialog_stability_content_files_and_case_tests_match' },
    @{ Module = 'inventory'; Name = 'dialog_stability_routine_and_release_cases_match' },
    @{ Module = 'inventory'; Name = 'dialog_stability_inventory_case_references_exist' },
    @{ Module = 'inventory'; Name = 'dialog_stability_inventory_matches_source' }
)
$dialogEntry = @($dialogPlan.Entries | Where-Object { $_.Path -eq 'dialog construction inventory' })[0]
foreach ($inventoryTest in $dialogInventoryTests) {
    $requiredFilter = 'test(/^app::tests::dialog_stability::' + $inventoryTest.Module + '::' + $inventoryTest.Name + '$/)'
    Assert-That ($dialogEntry.Filter.Contains($requiredFilter)) "dialog entry omitted required inventory check: $($inventoryTest.Name)"
    $inventorySource = [IO.File]::ReadAllText((Join-Path $repo ('src/app/tests/dialog_stability/' + $inventoryTest.Module + '.rs')), [Text.Encoding]::UTF8)
    Assert-That ($inventorySource.Contains('fn ' + $inventoryTest.Name + '(')) "selected inventory check does not exist in product source: $($inventoryTest.Name)"
}
# A merged legacy filter is optional only if every represented path is covered.
foreach ($dedupPaths in @(
    @('src/foo/mod.rs', 'src/foo.rs'),
    @('src/foo.rs', 'src/foo/mod.rs')
)) {
    $dedupPlan = Get-MivFocusedPlan $fixture $dedupPaths
    $dedupLegacy = @($dedupPlan.Entries | Where-Object { $_.Filter -eq 'test(~foo::)' })
    Assert-That ($dedupLegacy.Count -eq 1 -and -not $dedupLegacy[0].AllowEmptyLegacy) 'deduplication hid an uncovered changed path'
}
$coveredPlan = Get-MivFocusedPlan $fixture @('src/anim_export_ui.rs')
Assert-That ($coveredPlan.Entries[0].AllowEmptyLegacy -and -not $coveredPlan.Entries[1].AllowEmptyLegacy) 'empty permission leaked into the dialog entry'
$dialogBroad = Get-MivFocusedPlan $fixture @('src/app.rs')
Assert-That ($dialogBroad.BroadPaths -contains 'src/app.rs' -and $dialogBroad.DialogCaseCount -eq 1) 'dialog selection weakened a broad path'
$dialogBroadRun = Run-Script 'test-focused.ps1' @('-Path', 'src/app.rs', '-PlanOnly')
Assert-That ($dialogBroadRun.ExitCode -eq 2) 'dialog mapping changed broad exit 2'
$dialogHarness = Get-MivFocusedPlan $fixture @('src/app/tests/dialog_stability/probe.rs', 'src/app/tests/dialog_stability/cases_stage2_example.rs')
Assert-That ($dialogHarness.Entries.Count -eq 1 -and $dialogHarness.Entries[0].Filter.Contains('cases_preferences::') -and $dialogHarness.Entries[0].Filter.Contains('cases_stage2_example::')) 'harness changes omitted everyday/self tests or their changed cases module'
$dialogHelpers = Get-MivFocusedPlan $fixture @('src/app/tests/dialog_stability/cases_preferences/controls.rs', 'src/app/tests/dialog_stability/cases_preferences/children.rs')
Assert-That ($dialogHelpers.Entries.Count -eq 1 -and $dialogHelpers.Entries[0].Filter.Contains('(test(/^app::tests::dialog_stability::cases_preferences::/))')) 'case helper children selected empty helper filters or duplicated the owner module'
$dialogStage1 = Get-MivFocusedPlan $fixture @('src/app/tests/dialog_stability/cases_a.rs', 'src/app/tests/dialog_stability/cases_b.rs')
Assert-That ($dialogStage1.Entries.Count -eq 1) 'stage 1 fixture files selected empty per-file filters instead of root registrations'
foreach ($broken in @(
    $dialogSites.Replace('Site { file: "src/foo.rs", function: "draw", count: 1, cases: &["alpha"], reason: "" },', 'Site { bad },'),
    $dialogSites.Replace('cases: &["alpha"]', 'cases: &["invalid-name"]'),
    $dialogSites.Replace('reason: "GPU fixture is unavailable"', 'reason: ""'),
    $dialogSites.Replace('ContentFile { file:', 'ContentFile { unknown:'),
    "const SITES: &[Site] = &[`n];`nconst CONTENT_FILES: &[ContentFile] = &[`n];`n"
)) {
    [IO.File]::WriteAllText($dialogSitesPath, $broken, $utf8)
    $refused = $false
    try { [void] (Get-MivFocusedPlan $fixture @('src/foo.rs')) } catch { $refused = $true }
    Assert-That $refused 'broken dialog inventory was silently accepted'
}
[IO.File]::WriteAllText($dialogSitesPath, $dialogSites, $utf8)
# Parse and execute the case/inventory union with nextest, like the typing probe.
$dialogLibBefore = [IO.File]::ReadAllText((Join-Path $fixture 'src/lib.rs'), [Text.Encoding]::UTF8)
$dialogFixtureTests = @'
#[test] fn dialog_stability_alpha() {}
#[test] fn dialog_stability_gamma() {}
#[test] fn not_dialog_stability_alpha() { panic!(); }
#[test] fn dialog_stability_alpha_suffix() { panic!(); }
mod app {
    mod tests {
        mod dialog_stability {
            // Stand in for the product wrapper/COVERAGE/content-table checks.
            // Build declaration text so the expectation itself cannot match.
            fn assert_dialog_wrappers() {
                const COVERAGE: &[&str] = &["alpha", "gamma"];
                let source = include_str!("lib.rs");
                for case in COVERAGE {
                    let declaration = format!("#[test] fn dialog_stability_{}() {{}}", case);
                    assert!(source.contains(&declaration), "missing dialog wrapper: {}", case);
                }
            }
            mod construction {
                #[test] fn dialog_stability_content_files_and_case_tests_match() { super::assert_dialog_wrappers(); }
            }
            mod inventory {
                #[test] fn dialog_stability_routine_and_release_cases_match() { super::assert_dialog_wrappers(); }
                #[test] fn dialog_stability_inventory_case_references_exist() { super::assert_dialog_wrappers(); }
                #[test] fn dialog_stability_inventory_matches_source() { super::assert_dialog_wrappers(); }
            }
        }
    }
}
'@
try {
    [IO.File]::AppendAllText((Join-Path $fixture 'src/lib.rs'), "`n$dialogFixtureTests`n", $utf8)
    $dialogRun = Run-Script 'test-focused.ps1' @('-Path', 'src/foo.rs')
    Assert-That ($dialogRun.ExitCode -eq 0 -and $dialogRun.StdOut.Contains('dialog inventory selected cases: 1') -and $dialogRun.StdOut.Contains('PASS: 5 tests') -and $dialogRun.StdOut.Contains('PASS: 2 tests')) 'dialog union did not select its registered fixture and four inventory checks plus existing module tests'
    # No mod declaration or inline test exists for this content renderer.
    # The empty legacy entry must not stop two cases and four inventory checks.
    $emptyLegacy = Run-Script 'test-focused.ps1' @('-Path', 'src/anim_export_ui.rs')
    Assert-That ($emptyLegacy.ExitCode -eq 0 -and $emptyLegacy.StdOut.Contains('[test-focused] ZERO: src/anim_export_ui.rs') -and $emptyLegacy.StdOut.Contains('PASS: 6 tests')) 'empty legacy module prevented additive dialog cases/inventory checks from running'
    # Keep alpha runnable while gamma alone loses its wrapper. A positive case
    # count must not mask the registration/COVERAGE failures in the same entry.
    $partialLibPath = Join-Path $fixture 'src/lib.rs'
    $partialLibBefore = [IO.File]::ReadAllText($partialLibPath, [Text.Encoding]::UTF8)
    try {
        $partialLib = $partialLibBefore.Replace('#[test] fn dialog_stability_gamma() {}', '')
        Assert-That ($partialLib -cne $partialLibBefore -and $partialLib.Contains('#[test] fn dialog_stability_alpha() {}')) 'partial wrapper fixture did not remove gamma alone'
        [IO.File]::WriteAllText($partialLibPath, $partialLib, $utf8)
        $partialDialog = Run-Script 'test-focused.ps1' @('-Path', 'src/anim_export_ui.rs')
        Assert-That ($partialDialog.ExitCode -ne 0 -and $partialDialog.StdOut.Contains('[test-focused] ZERO: src/anim_export_ui.rs') -and -not $partialDialog.StdOut.Contains('FAIL: zero matches: dialog construction inventory')) 'one missing wrapper was accepted or mistaken for empty coverage'
        $partialRun = Get-ChildItem (Join-Path $fixture 'target/test-focused/runs') -Directory | Sort-Object Name -Descending | Select-Object -First 1
        $partialSummary = Get-MivJUnitSummary (Join-Path $partialRun.FullName 'junit.xml')
        Assert-That ($partialSummary.Passed -eq 1 -and $partialSummary.Failed -eq 4 -and $partialSummary.Executed -eq 5) 'partial coverage did not run the surviving case and fail all four inventory checks'
    } finally { [IO.File]::WriteAllText($partialLibPath, $partialLibBefore, $utf8) }
    $allEmptyEntry = Join-Path $fixture 'target/all-empty-focused.ps1'
    $allEmptyWrapper = (Join-Path $PSScriptRoot 'test-focused.ps1').Replace("'", "''")
    $allEmptyRepo = $fixture.Replace("'", "''")
    [IO.File]::WriteAllText($allEmptyEntry, "& '$allEmptyWrapper' -RepoRoot '$allEmptyRepo' -Path @('src/no_inline_a.rs', 'src/no_inline_b.rs')`nexit `$LASTEXITCODE`n", $utf8)
    $allEmpty = Invoke-MivTool 'powershell.exe' @('-NoProfile', '-NonInteractive', '-File', $allEmptyEntry) $repo
    Assert-That ($allEmpty.ExitCode -eq 4 -and $allEmpty.StdOut.Contains('FAIL: zero matches: src/no_inline_a.rs')) 'an uncovered empty entry did not fail immediately'
    [IO.File]::WriteAllText($allEmptyEntry, "& '$allEmptyWrapper' -RepoRoot '$allEmptyRepo' -Path @('src/foo.rs', 'src/no_inline_a.rs')`nexit `$LASTEXITCODE`n", $utf8)
    $uncoveredEmpty = Invoke-MivTool 'powershell.exe' @('-NoProfile', '-NonInteractive', '-File', $allEmptyEntry) $repo
    Assert-That ($uncoveredEmpty.ExitCode -eq 4 -and $uncoveredEmpty.StdOut.Contains('PASS:') -and $uncoveredEmpty.StdOut.Contains('FAIL: zero matches: src/no_inline_a.rs')) 'another successful entry masked an uncovered empty entry'
    # Even when its legacy entry is covered, the dialog entry itself is required.
    $dialogLibPath = Join-Path $fixture 'src/lib.rs'
    $dialogLibWithTests = [IO.File]::ReadAllText($dialogLibPath, [Text.Encoding]::UTF8)
    try {
        [IO.File]::WriteAllText($dialogLibPath, $dialogLibBefore, $utf8)
        $emptyDialog = Run-Script 'test-focused.ps1' @('-Path', 'src/anim_export_ui.rs')
        Assert-That ($emptyDialog.ExitCode -eq 4 -and $emptyDialog.StdOut.Contains('FAIL: zero matches: dialog construction inventory')) 'empty dialog coverage was treated as an optional legacy filter'
    } finally { [IO.File]::WriteAllText($dialogLibPath, $dialogLibWithTests, $utf8) }
    # An actual failed test is not a zero-match entry and still fails promptly.
    $dialogFooPath = Join-Path $fixture 'src/foo.rs'
    $dialogFooBefore = [IO.File]::ReadAllText($dialogFooPath, [Text.Encoding]::UTF8)
    try {
        [IO.File]::WriteAllText($dialogFooPath, '#[test] fn alpha() { panic!("deliberate failure"); }', $utf8)
        $actualFailure = Run-Script 'test-focused.ps1' @('-Path', 'src/foo.rs')
        Assert-That ($actualFailure.ExitCode -ne 0 -and -not $actualFailure.StdOut.Contains('ZERO: src/foo.rs')) 'failed tests were treated as an empty legacy entry'
    } finally { [IO.File]::WriteAllText($dialogFooPath, $dialogFooBefore, $utf8) }
} finally {
    [IO.File]::WriteAllText((Join-Path $fixture 'src/lib.rs'), $dialogLibBefore, $utf8)
    [IO.File]::Delete($dialogSitesPath)
    [IO.File]::Delete($dialogRootPath)
}
Assert-That ($null -eq (Read-MivDialogInventory $fixture)) 'absent fixture inventory was not treated as no mappings'
Write-Host '[test-test-tools] dialog inventory: strict rows, child/content/shared mappings, additive integrity checks, partial wrapper failure, deduplication, broad exit and nextest regex PASS'
$docs = Run-Script 'test-focused.ps1' @('-Path', 'docs/example.md')
Assert-That ($docs.ExitCode -eq 2 -and $docs.StdOut.Contains('docs/example.md')) 'unmapped documentation was silently dropped'
# Use a PS entry script for array arguments (powershell.exe -File does not bind
# a multi-element string[] reliably). Mix one selectable and one unsupported path.
$focusedRunsBefore = @(Get-ChildItem (Join-Path $fixture 'target/test-focused/runs') -Directory).Count
foreach ($unsupported in @('testdata/input.wav', 'scripts/tool.ps1', 'crates/unsupported-patch/src/lib.rs', 'vendor/egui/src/lib.rs', '.config/nextest.toml', 'build.rs', 'Cargo.toml', 'Cargo.lock', 'helper/build.rs', 'helper/Cargo.toml', 'helper/fixture.bin', 'docs/example.md', 'tests/integration.rs', 'tests/common/mod.rs')) {
    $mixedPlan = Get-MivFocusedPlan $fixture @('src/foo.rs', $unsupported)
    Assert-That ($mixedPlan.Entries.Count -eq 1 -and $mixedPlan.BroadPaths -contains $unsupported) "mixed plan omitted unsupported path: $unsupported"
    $entryScript = Join-Path $fixture 'target/mixed-focused.ps1'
    $wrapper = (Join-Path $PSScriptRoot 'test-focused.ps1').Replace("'", "''")
    $fixtureQuoted = $fixture.Replace("'", "''")
    [IO.File]::WriteAllText($entryScript, "& '$wrapper' -RepoRoot '$fixtureQuoted' -Path @('src/foo.rs', '$unsupported')`nexit `$LASTEXITCODE`n", $utf8)
    $mixed = Invoke-MivTool 'powershell.exe' @('-NoProfile', '-NonInteractive', '-File', $entryScript) $repo
    Assert-That ($mixed.ExitCode -eq 2 -and $mixed.StdOut.Contains($unsupported) -and $mixed.StdOut.Contains('test-lib-full.ps1')) "mixed changes were accepted: $unsupported $($mixed.StdOut)"
    Assert-That (@(Get-ChildItem (Join-Path $fixture 'target/test-focused/runs') -Directory).Count -eq $focusedRunsBefore) 'focused ran a partial selection before rejecting unsupported inputs'
    Write-Host "[test-test-tools] mixed selectable/unmapped $unsupported`: exit 2; no test run"
}
$escape = Run-Script 'test-focused.ps1' @('-Path', '../outside.rs')
Assert-That ($escape.ExitCode -ne 0) 'outside path was accepted'
Assert-That ((Get-FileHash -LiteralPath $index).Hash -eq $indexBefore) 'test tools changed the index'
if ($Benchmark) {
    # Optional reproducible scale check; no application or main crate is built.
    $benchRoot = Join-Path $fixture 'target/stat-cache-benchmark'
    foreach ($dir in @('src', 'testimage/flat', 'testimage/nested/sub')) {
        [void] [IO.Directory]::CreateDirectory((Join-Path $benchRoot $dir))
    }
    New-FixtureFfmpegInputs $benchRoot
    [void] (Invoke-MivGit $benchRoot @('init', '-q'))
    [void] (Invoke-MivGit (Join-Path $benchRoot 'testimage/nested') @('init', '-q'))
    [IO.File]::WriteAllText((Join-Path $benchRoot '.gitignore'), "target/`nvendor/`ntestimage/`n", $utf8)
    [IO.File]::WriteAllText((Join-Path $benchRoot 'Cargo.toml'), "[package]`nname = `"mimageviewer`"`nversion = `"0.0.0`"`nedition = `"2021`"`n[workspace]`nmembers = [`"viewer_context_audit`"]`n", $utf8)
    Copy-Item -LiteralPath (Join-Path $fixture 'viewer_context_audit') -Destination $benchRoot -Recurse
    [IO.File]::WriteAllText((Join-Path $benchRoot 'src/lib.rs'), '#[test] fn benchmark_fixture() { assert_eq!(2 + 2, 4); }', $utf8)
    $benchLock = Invoke-MivTool 'cargo' @('generate-lockfile', '--offline') $benchRoot
    Assert-That ($benchLock.ExitCode -eq 0) 'cannot prepare benchmark lockfile'
    $bytes = New-Object byte[] 65536
    $random = New-Object Random 20261016
    $random.NextBytes($bytes)
    for ($i = 0; $i -lt 21247; $i++) {
        $dir = if ($i -lt 20000) { 'testimage/flat' } else { 'testimage/nested/sub' }
        $path = Join-Path $benchRoot ($dir + '/' + $i.ToString('D5') + '.bin')
        [IO.File]::WriteAllBytes($path, $bytes)
        [IO.File]::SetLastWriteTimeUtc($path, $oldTime)
    }
    $measurements = New-Object 'System.Collections.Generic.List[object]'
    $benchId = $null
    foreach ($mode in @('uncached', 'populate', 'warm-1', 'warm-2', 'warm-3')) {
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $id = Get-MivSourceId $benchRoot -NoCache:($mode -eq 'uncached') -ForceHash:($mode -eq 'populate')
        $seconds = $watch.Elapsed.TotalSeconds
        if ($null -eq $benchId) { $benchId = $id }
        Assert-That ($id -eq $benchId) "benchmark identity mismatch: $mode"
        $measurements.Add([pscustomobject]@{ Mode = $mode; Seconds = $seconds; Source = $id })
    }
    $benchArgs = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $PSScriptRoot 'test-lib-full.ps1'), '-RepoRoot', $benchRoot, '-MinimumTests', '1')
    $prime = Invoke-MivTool 'powershell.exe' $benchArgs $repo
    Assert-That ($prime.ExitCode -eq 0 -and $prime.StdOut.Contains('PASS: 1 passed')) "benchmark receipt preparation failed: $($prime.StdOut) $($prime.StdErr)"
    $benchRuns = @(Get-ChildItem (Join-Path $benchRoot 'target/test-lib-full/runs') -Directory).Count
    foreach ($iteration in 1..3) {
        $hit = Invoke-MivTool 'powershell.exe' $benchArgs $repo
        Assert-That ($hit.ExitCode -eq 0 -and $hit.StdOut.Contains('HIT') -and $hit.StdOut.Contains("source=$benchId")) 'benchmark did not reuse the receipt'
        Assert-That (@(Get-ChildItem (Join-Path $benchRoot 'target/test-lib-full/runs') -Directory).Count -eq $benchRuns) 'benchmark HIT created a test run'
        [IO.File]::WriteAllText((Join-Path $benchRoot "target/hit-$iteration.log"), $hit.StdOut + $hit.StdErr, $utf8)
        $measurements.Add([pscustomobject]@{ Mode = "ledger-hit-$iteration"; Seconds = $hit.Seconds; Source = $benchId })
    }
    $resultPath = Join-Path $benchRoot 'target/measurements.json'
    [IO.File]::WriteAllText($resultPath, ($measurements | ConvertTo-Json), $utf8)
    Write-Host '[test-test-tools] benchmark: 21,247 binary fixtures, 1,392,443,392 bytes; 1,247 files in a nested repository'
    Write-Host ($measurements | Format-Table -AutoSize | Out-String)
    Write-Host "[test-test-tools] benchmark results: $resultPath"
}
Write-Host "[test-test-tools] PASS; disposable fixtures/logs retained at $fixture"
