# Noninteractive hook/installer regression tests. Only fake Cargo/LFS/Python are run.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$utf8 = New-Object Text.UTF8Encoding($false)
$failures = New-Object 'System.Collections.Generic.List[string]'
$passed = 0
$tempBase = [IO.Path]::GetFullPath($env:TEMP)
$fixture = Join-Path $tempBase ('miv-git-hooks-' + [guid]::NewGuid().ToString('N'))
$repo = Join-Path $fixture 'repo with spaces'
$bin = Join-Path $fixture 'fake bin'
$emptyConfig = Join-Path $fixture 'empty.gitconfig'
$installer = Join-Path $PSScriptRoot 'install-git-hooks.ps1'
$template = Join-Path $PSScriptRoot 'git-hooks/pre-push'

function Assert-That([bool] $Condition, [string] $Message) {
    if (-not $Condition) { throw $Message }
}
function Test-Case([string] $Name, [scriptblock] $Body) {
    try {
        & $Body
        $script:passed++
        Write-Host "PASS: $Name"
    } catch {
        $script:failures.Add("${Name}: $($_.Exception.Message)")
        Write-Host "FAIL: ${Name}: $($_.Exception.Message)"
    }
}
function Quote-Argument([string] $Value) {
    # Windows CommandLineToArgvW quoting, including trailing backslashes.
    return '"' + [regex]::Replace([regex]::Replace($Value, '(\\*)"', '$1$1\"'), '(\\+)$', '$1$1') + '"'
}
function Run-Process {
    param([string] $File, [string[]] $Arguments, [string] $InputText = '', [hashtable] $Environment = @{})
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $File
    $info.Arguments = ($Arguments | ForEach-Object { Quote-Argument $_ }) -join ' '
    $info.WorkingDirectory = $repo
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    # Ignore inherited worktree/config overrides, hooksPath, filters and signing.
    foreach ($key in @($info.EnvironmentVariables.Keys)) {
        if ($key -like 'GIT_*' -or $key -like 'FAKE_*' -or $key -eq 'PUSH_SKIP_CHECKS') {
            $info.EnvironmentVariables.Remove($key)
        }
    }
    $info.EnvironmentVariables['GIT_CONFIG_NOSYSTEM'] = '1'
    $info.EnvironmentVariables['GIT_CONFIG_GLOBAL'] = $emptyConfig
    $info.EnvironmentVariables['GIT_TERMINAL_PROMPT'] = '0'
    foreach ($key in $Environment.Keys) { $info.EnvironmentVariables[$key] = [string] $Environment[$key] }
    $process = New-Object Diagnostics.Process
    $process.StartInfo = $info
    # .NET Framework builds the redirected stdin writer from [Console]::InputEncoding
    # and writes that encoding's preamble when the process starts. A host whose input
    # encoding is UTF-8 with BOM (e.g. the agent's PowerShell tool) would prepend
    # EF BB BF to every child's stdin. Use BOM-less UTF-8 for the start only.
    $savedInputEncoding = $null
    try {
        $savedInputEncoding = [Console]::InputEncoding
        [Console]::InputEncoding = $utf8
    } catch {
        $savedInputEncoding = $null
        if ([Console]::InputEncoding.GetPreamble().Length -ne 0) {
            throw "Cannot set a BOM-less console input encoding for child stdin: $_"
        }
    }
    try {
        try { [void] $process.Start() }
        finally { if ($null -ne $savedInputEncoding) { [Console]::InputEncoding = $savedInputEncoding } }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $inputBytes = $utf8.GetBytes($InputText)
        $process.StandardInput.BaseStream.Write($inputBytes, 0, $inputBytes.Length)
        $process.StandardInput.Close()
        if (-not $process.WaitForExit(60000)) {
            $process.Kill()
            throw "Process timed out: $File"
        }
        return [pscustomobject]@{ Code = $process.ExitCode; Out = $stdout.Result; Err = $stderr.Result }
    } finally { $process.Dispose() }
}
function Git([string[]] $GitArgs) {
    $result = Run-Process 'git' $GitArgs
    if ($result.Code -ne 0) { throw "git $($GitArgs -join ' '): $($result.Err)" }
    return $result.Out.Trim()
}
function Find-GitSh {
    # Same Git for Windows locations/exec-path strategy as Find-GitBash.
    $candidates = @('C:\Program Files\Git\usr\bin\sh.exe', 'C:\Program Files\Git\bin\sh.exe')
    if ($env:ProgramFiles) { $candidates += Join-Path $env:ProgramFiles 'Git/usr/bin/sh.exe' }
    $execPath = Git @('--exec-path')
    foreach ($relative in @('../../../usr/bin/sh.exe', '../../../bin/sh.exe')) {
        $candidates += Join-Path $execPath $relative
    }
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { return [IO.Path]::GetFullPath($candidate) }
    }
    throw 'Git for Windows sh.exe not found (checked known paths and git --exec-path).'
}
function Install([switch] $DryRun) {
    $arguments = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $installer, '-RepoRoot', $repo)
    if ($DryRun) { $arguments += '-DryRun' }
    $result = Run-Process 'powershell.exe' $arguments
    Assert-That ($result.Code -eq 0) "Installer failed: $($result.Out) $($result.Err)"
    return $result.Out
}
function File-Text([string] $Path) {
    if ([IO.File]::Exists($Path)) { return [IO.File]::ReadAllText($Path) }
    return ''
}
function Bytes-Key([string] $Path) { return [Convert]::ToBase64String([IO.File]::ReadAllBytes($Path)) }
function Ref-Line([string] $Name, [string] $Sha, [string] $RemoteSha = $oldCommit) {
    return "$Name $Sha $Name $RemoteSha`n"
}
function Check-Hook {
    param([string] $Lines, [int] $Code = 0, [int] $CargoCount = 4, [bool] $Lfs = $true,
        [hashtable] $ExtraEnv = @{}, [string[]] $Messages = @())
    foreach ($path in @($cargoArgs, $cargoInput, $lfsArgs, $lfsInput)) {
        if ([IO.File]::Exists($path)) { [IO.File]::Delete($path) }
    }
    $environment = @{
        PATH = "$bin;$shTools;$env:PATH"
        # Git prepends its exec path to PATH when dispatching external commands.
        GIT_EXEC_PATH = $bin
        FAKE_CARGO_ARGS = $cargoArgs
        FAKE_CARGO_INPUT = $cargoInput
        FAKE_LFS_ARGS = $lfsArgs
        FAKE_LFS_INPUT = $lfsInput
    }
    foreach ($key in $ExtraEnv.Keys) { $environment[$key] = $ExtraEnv[$key] }
    $result = Run-Process $sh @($hook, 'origin', $remoteUrl) $Lines $environment
    Assert-That ($result.Code -eq $Code) "Expected exit $Code, got $($result.Code): $($result.Err)"
    $expectedCargo = (@('fmt --all --check', 'clippy --all-targets',
        'check -p mimageviewer --all-targets --features test-script --message-format=json',
        'check --bin mimageviewer-core --features portable') | Select-Object -First $CargoCount) -join "`n"
    if ($CargoCount -gt 0) { $expectedCargo += "`n" }
    Assert-That ((File-Text $cargoArgs) -ceq $expectedCargo) "Wrong Cargo commands/order: $(File-Text $cargoArgs)"
    Assert-That ((File-Text $cargoInput) -ceq '') 'Cargo consumed stdin'
    if ($Lfs) {
        Assert-That ((File-Text $lfsArgs) -ceq "pre-push`norigin`n$remoteUrl`n") 'LFS argv changed'
        $actualInput = [IO.File]::ReadAllBytes($lfsInput)
        $expectedInput = $utf8.GetBytes($Lines)
        $head = ($actualInput | Select-Object -First 8 | ForEach-Object { $_.ToString('x2') }) -join ' '
        Assert-That ([Convert]::ToBase64String($actualInput) -ceq [Convert]::ToBase64String($expectedInput)) "LFS stdin bytes changed: expected $($expectedInput.Length) bytes, got $($actualInput.Length) (first bytes: $head)"
    } else {
        Assert-That (-not [IO.File]::Exists($lfsArgs)) 'LFS must not be called'
    }
    foreach ($message in $Messages) {
        Assert-That ($result.Err.Contains($message)) "Missing diagnostic: $message; got $($result.Err)"
    }
}

try {
    [void] [IO.Directory]::CreateDirectory($repo)
    [void] [IO.Directory]::CreateDirectory($bin)
    [IO.File]::WriteAllText($emptyConfig, '', $utf8)
    [void] (Git @('init', '--template='))
    [void] (Git @('config', 'core.hooksPath', '.git/hooks'))
    [void] (Git @('config', 'user.name', 'Hook Test'))
    [void] (Git @('config', 'user.email', 'hook-test@example.invalid'))
    [void] (Git @('config', 'commit.gpgSign', 'false'))
    [void] (Git @('config', 'tag.gpgSign', 'false'))
    $sh = Find-GitSh
    # usr/bin holds cat/mktemp/rm even if sh was found in bin.
    $shTools = Split-Path -Parent $sh
    if (Test-Path -LiteralPath (Join-Path $shTools '../usr/bin/cat.exe')) {
        $shTools = [IO.Path]::GetFullPath((Join-Path $shTools '../usr/bin'))
    }
    $hook = Join-Path $repo '.git/hooks/pre-push'

    Test-Case 'Source encodings: ASCII PowerShell and LF shell' {
        foreach ($path in @($installer, $PSCommandPath)) {
            Assert-That (@([IO.File]::ReadAllBytes($path) | Where-Object { $_ -gt 127 }).Count -eq 0) "Non-ASCII: $path"
        }
        $bytes = [IO.File]::ReadAllBytes($template)
        Assert-That ($bytes -notcontains 13) 'Hook contains CR bytes'
        Assert-That ($bytes[0] -eq 35 -and $bytes[-1] -eq 10) 'Hook must start with shebang and end with LF'
    }
    Test-Case 'Installer DryRun: fresh destination creates nothing' {
        [void] (Install -DryRun)
        Assert-That (-not (Test-Path -LiteralPath (Split-Path -Parent $hook))) 'DryRun created hooks directory'
    }
    Test-Case 'Installer fresh install: relative hooks path, exact bytes and printed destination' {
        $output = Install
        Assert-That ((Bytes-Key $hook) -ceq (Bytes-Key $template)) 'Installed bytes differ'
        Assert-That ($output.Contains($hook)) 'Destination path not printed'
    }
    Test-Case 'Installer identical: already up to date, no backup or write' {
        $before = [IO.File]::GetLastWriteTimeUtc($hook)
        $output = Install
        Assert-That ($output.Contains('already up to date')) 'Missing identical message'
        Assert-That ([IO.File]::GetLastWriteTimeUtc($hook) -eq $before) 'Identical hook rewritten'
        Assert-That (@(Get-ChildItem -LiteralPath (Split-Path -Parent $hook) -Filter 'pre-push.bak-*').Count -eq 0) 'Unexpected backup'
    }
    [IO.File]::WriteAllText($hook, "old hook`r`n", $utf8)
    Test-Case 'Installer DryRun: different destination left untouched' {
        $before = Bytes-Key $hook
        [void] (Install -DryRun)
        Assert-That ((Bytes-Key $hook) -ceq $before) 'DryRun rewrote hook'
        Assert-That (@(Get-ChildItem -LiteralPath (Split-Path -Parent $hook) -Filter 'pre-push.bak-*').Count -eq 0) 'DryRun created backup'
    }
    Test-Case 'Installer different: timestamped backup preserves original bytes' {
        [void] (Install)
        $backups = @(Get-ChildItem -LiteralPath (Split-Path -Parent $hook) -Filter 'pre-push.bak-*')
        Assert-That ($backups.Count -eq 1 -and $backups[0].Name -match '^pre-push\.bak-\d{8}-\d{6}$') 'Wrong backup name/count'
        Assert-That ((File-Text $backups[0].FullName) -ceq "old hook`r`n") 'Backup bytes changed'
        Assert-That ((Bytes-Key $hook) -ceq (Bytes-Key $template)) 'Replacement differs'
    }
    Test-Case 'Installer default RepoRoot: parent of the script directory' {
        # Run a copy placed in the fixture repo without -RepoRoot (PowerShell 5.1
        # leaves $PSScriptRoot empty inside param() defaults).
        $copyDir = Join-Path $repo 'scripts'
        [void] [IO.Directory]::CreateDirectory((Join-Path $copyDir 'git-hooks'))
        [IO.File]::Copy($installer, (Join-Path $copyDir 'install-git-hooks.ps1'), $true)
        [IO.File]::Copy($template, (Join-Path $copyDir 'git-hooks/pre-push'), $true)
        $result = Run-Process 'powershell.exe' @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $copyDir 'install-git-hooks.ps1'), '-DryRun')
        Assert-That ($result.Code -eq 0) "Default RepoRoot failed: $($result.Out) $($result.Err)"
        Assert-That ($result.Out.Contains($hook)) "Default RepoRoot resolved elsewhere: $($result.Out)"
        Remove-Item -LiteralPath $copyDir -Recurse -Force
    }
    Test-Case 'Installer absolute core.hooksPath: DryRun and install' {
        $absoluteHooks = Join-Path $fixture 'shared hooks'
        [void] (Git @('config', 'core.hooksPath', $absoluteHooks))
        try {
            [void] (Install -DryRun)
            Assert-That (-not (Test-Path -LiteralPath $absoluteHooks)) 'DryRun created absolute hooks path'
            $output = Install
            $absoluteHook = Join-Path $absoluteHooks 'pre-push'
            Assert-That ($output.Contains($absoluteHook)) 'Wrong absolute destination'
            Assert-That ((Bytes-Key $absoluteHook) -ceq (Bytes-Key $template)) 'Absolute hooksPath ignored'
        } finally { [void] (Git @('config', 'core.hooksPath', '.git/hooks')) }
    }

    # Report an unavailable shell once, before attempting the hook cases.
    $shellProbe = Run-Process $sh @('--version')
    Assert-That ($shellProbe.Code -eq 0) "Git for Windows sh cannot start (exit $($shellProbe.Code)); 20 hook cases not run: $($shellProbe.Err)"

    [IO.File]::WriteAllText((Join-Path $repo 'content.txt'), "old`n", $utf8)
    [void] (Git @('add', 'content.txt'))
    [void] (Git @('commit', '-m', 'old tree'))
    $oldCommit = Git @('rev-parse', 'HEAD')
    [void] (Git @('tag', 'old-tag'))
    [IO.File]::WriteAllText((Join-Path $repo 'content.txt'), "new`n", $utf8)
    [void] (Git @('add', 'content.txt'))
    [void] (Git @('commit', '-m', 'new tree'))
    $sameTreeCommit = Git @('rev-parse', 'HEAD')
    [void] (Git @('commit', '--allow-empty', '-m', 'same tree'))
    $headCommit = Git @('rev-parse', 'HEAD')
    $branch = Git @('symbolic-ref', '--short', 'HEAD')
    [void] (Git @('tag', 'lightweight'))
    [void] (Git @('tag', '-a', 'annotated', '-m', 'at HEAD'))
    $annotated = Git @('rev-parse', 'annotated')
    $headTree = Git @('rev-parse', 'HEAD^{tree}')
    $blob = Git @('rev-parse', 'HEAD:content.txt')
    [void] (Git @('tag', '-a', 'tree-tag', $headTree, '-m', 'tree'))
    [void] (Git @('tag', 'blob-tag', $blob))
    $treeTag = Git @('rev-parse', 'tree-tag')
    $zero = '0' * $headCommit.Length
    $remoteUrl = 'https://example.invalid/a repo.git'
    $cargoArgs = Join-Path $fixture 'cargo.args'
    $cargoInput = Join-Path $fixture 'cargo.stdin'
    $lfsArgs = Join-Path $fixture 'lfs.args'
    $lfsInput = Join-Path $fixture 'lfs.stdin'
    [IO.File]::WriteAllText((Join-Path $bin 'cargo'), (@'
#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_CARGO_ARGS"
cat >> "$FAKE_CARGO_INPUT"
if [ "$FAKE_CARGO_FAIL" = "$1" ]; then exit 7; fi
if [ "$FAKE_CARGO_FAIL" = portable ] && [ "$2" = --bin ]; then exit 7; fi
exit 0
'@).Replace("`r`n", "`n") + "`n", $utf8)
    $fakePython = (@'
#!/bin/sh
if [ "$1" = -3 ]; then shift; fi
if [ "$1" = -c ]; then exit "${FAKE_PYTHON_MISSING:-0}"; fi
if [ "$1" != scripts/check_rust_warnings.py ]; then echo "wrong warning script" >&2; exit 8; fi
if [ -n "$FAKE_WARNING_FAIL" ]; then echo "new rustc warning" >&2; exit 1; fi
cargo check -p mimageviewer --all-targets --features test-script --message-format=json
'@).Replace("`r`n", "`n") + "`n"
    foreach ($name in @('python3', 'python', 'py')) {
        [IO.File]::WriteAllText((Join-Path $bin $name), $fakePython, $utf8)
    }
    [IO.File]::WriteAllText((Join-Path $bin 'git-lfs'), (@'
#!/bin/sh
printf '%s\n' "$@" >> "$FAKE_LFS_ARGS"
cat >> "$FAKE_LFS_INPUT"
exit "${FAKE_LFS_EXIT:-0}"
'@).Replace("`r`n", "`n") + "`n", $utf8)
    $headLine = Ref-Line "refs/heads/$branch" $headCommit
    Test-Case 'HEAD push: four checks and original LFS stdin/argv' { Check-Hook $headLine }
    Test-Case 'Lightweight tag at HEAD' { Check-Hook (Ref-Line 'refs/tags/lightweight' $headCommit) }
    Test-Case 'Annotated tag at HEAD: peel to commit' { Check-Hook (Ref-Line 'refs/tags/annotated' $annotated) }
    Test-Case 'Tag at different tree: stop with ref/commit/HEAD and next steps' {
        Check-Hook (Ref-Line 'refs/tags/old-tag' $oldCommit) -Code 1 -CargoCount 0 -Lfs $false -Messages @('refs/tags/old-tag', $oldCommit, $headCommit, 'checkout', 'separately', 'PUSH_SKIP_CHECKS=1')
    }
    Test-Case 'Same tree different commit: four checks' { Check-Hook (Ref-Line 'refs/heads/same-tree' $sameTreeCommit) }
    Test-Case 'Two refs with different trees: no checks even after matching ref' {
        Check-Hook ($headLine + (Ref-Line 'refs/tags/old-tag' $oldCommit)) -Code 1 -CargoCount 0 -Lfs $false
    }
    Test-Case 'Multiple matching refs: checks once, LFS receives full multiline input' {
        Check-Hook ($headLine + (Ref-Line 'refs/tags/annotated' $annotated) + (Ref-Line 'refs/heads/same-tree' $sameTreeCommit))
    }
    Test-Case 'New branch: remote SHA zero still runs checks' { Check-Hook (Ref-Line 'refs/heads/new' $headCommit $zero) }
    Test-Case 'Detached HEAD: four checks' {
        [void] (Git @('checkout', '--detach', $headCommit))
        try { Check-Hook $headLine } finally { [void] (Git @('checkout', $branch)) }
    }
    Test-Case 'Delete only: no Cargo, original input to LFS' { Check-Hook ("(delete) $zero refs/heads/old $oldCommit`n") -CargoCount 0 }
    Test-Case 'Annotated tree tag only: no Cargo, LFS runs' { Check-Hook (Ref-Line 'refs/tags/tree-tag' $treeTag) -CargoCount 0 }
    Test-Case 'Blob tag only: no Cargo, LFS runs' { Check-Hook (Ref-Line 'refs/tags/blob-tag' $blob) -CargoCount 0 }
    Test-Case 'Empty input: no Cargo, LFS runs' { Check-Hook '' -CargoCount 0 }
    Test-Case 'PUSH_SKIP_CHECKS=1 bypasses mismatched tree, preserves LFS input' {
        Check-Hook (Ref-Line 'refs/tags/old-tag' $oldCommit) -CargoCount 0 -ExtraEnv @{ PUSH_SKIP_CHECKS = '1' }
    }
    Test-Case 'LFS failure: exact exit code propagated' { Check-Hook $headLine -Code 23 -ExtraEnv @{ FAKE_LFS_EXIT = '23' } }
    Test-Case 'fmt failure: no clippy/check/LFS' { Check-Hook $headLine -Code 1 -CargoCount 1 -Lfs $false -ExtraEnv @{ FAKE_CARGO_FAIL = 'fmt' } }
    Test-Case 'clippy failure: no portable check/LFS' { Check-Hook $headLine -Code 1 -CargoCount 2 -Lfs $false -ExtraEnv @{ FAKE_CARGO_FAIL = 'clippy' } }
    Test-Case 'warning cargo check failure: no portable check/LFS' {
        Check-Hook $headLine -Code 1 -CargoCount 3 -Lfs $false -ExtraEnv @{ FAKE_CARGO_FAIL = 'check' }
    }
    Test-Case 'warning increase: no portable check/LFS' {
        Check-Hook $headLine -Code 1 -CargoCount 2 -Lfs $false -ExtraEnv @{ FAKE_WARNING_FAIL = '1' } -Messages @('new rustc warning', 'warning gate failed', 'PUSH_SKIP_CHECKS=1')
    }
    Test-Case 'Python missing or unusable: fail closed before warning/portable check/LFS' {
        Check-Hook $headLine -Code 1 -CargoCount 2 -Lfs $false -ExtraEnv @{ FAKE_PYTHON_MISSING = '127' } -Messages @('Python 3.10+', 'push stopped', 'PUSH_SKIP_CHECKS=1')
    }
    Test-Case 'portable check failure: no LFS' { Check-Hook $headLine -Code 1 -Lfs $false -ExtraEnv @{ FAKE_CARGO_FAIL = 'portable' } }
    Test-Case 'Unresolvable HEAD: clear error, no Cargo/LFS' {
        [void] (Git @('symbolic-ref', 'HEAD', 'refs/heads/missing'))
        try {
            Check-Hook $headLine -Code 1 -CargoCount 0 -Lfs $false -Messages @('Git query failed', 'HEAD')
        } finally { [void] (Git @('symbolic-ref', 'HEAD', "refs/heads/$branch")) }
    }
    Test-Case 'Missing object: query failure is not a noncommit skip' {
        Check-Hook (Ref-Line 'refs/heads/missing' ('1' * $headCommit.Length)) -Code 1 -CargoCount 0 -Lfs $false -Messages @('Git query failed')
    }
} catch {
    $failures.Add("Setup/runner: $($_.Exception.Message)")
    Write-Host "FAIL: Setup/runner: $($_.Exception.Message)"
} finally {
    # Validate the unique absolute TEMP target and every directory before recursion.
    try {
        $resolved = [IO.Path]::GetFullPath($fixture)
        $prefix = $tempBase.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
        Assert-That ($resolved.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -and
            (Split-Path -Leaf $resolved) -match '^miv-git-hooks-[0-9a-f]{32}$') 'Unsafe cleanup target'
        if (Test-Path -LiteralPath $resolved) {
            $pending = New-Object 'System.Collections.Generic.Stack[string]'
            $pending.Push($resolved)
            while ($pending.Count -gt 0) {
                $directory = $pending.Pop()
                Assert-That (((Get-Item -LiteralPath $directory -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0) 'Cleanup encountered reparse point'
                foreach ($entry in Get-ChildItem -LiteralPath $directory -Force) {
                    Assert-That (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0) 'Cleanup encountered reparse point'
                    if ($entry.PSIsContainer) { $pending.Push($entry.FullName) }
                }
            }
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    } catch { $failures.Add("Cleanup: $($_.Exception.Message)") }
}
Write-Host "[test-git-hooks] $passed passed; $($failures.Count) failed."
if ($failures.Count -gt 0) {
    foreach ($failure in $failures) { Write-Host "  - $failure" }
    exit 1
}
exit 0
