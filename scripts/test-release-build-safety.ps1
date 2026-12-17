# Script-only regression checks for the unattended distribution-build switches.
# This script does not run Cargo, build product binaries, sign files, launch
# mImageViewer, stop processes, or touch APPDATA. A temporary native Cargo/Python stub
# validates the process-local Windows error mode and test-full.ps1 exit behavior.

[CmdletBinding()]
param([switch] $PowerShellOnly)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$buildDistPath = Join-Path $PSScriptRoot 'build-dist.ps1'
$buildReleasePath = Join-Path $PSScriptRoot 'build-release.ps1'
$buildPortablePath = Join-Path $PSScriptRoot 'build-portable.ps1'
$testFullPath = Join-Path $PSScriptRoot 'test-full.ps1'

function Assert-True {
    param(
        [bool] $Condition,
        [string] $Message
    )
    if (-not $Condition) { throw "[release-build-safety-test] $Message" }
}

function Get-ScriptAst {
    param([string] $Path)
    $tokens = $null
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile(
        $Path,
        [ref] $tokens,
        [ref] $errors
    )
    Assert-True ($errors.Count -eq 0) "PowerShell parse failed: $Path"
    return $ast
}

function Assert-OrderedText {
    param(
        [string] $Text,
        [string[]] $Needles,
        [string] $Label
    )
    $previous = -1
    foreach ($needle in $Needles) {
        $index = $Text.IndexOf($needle, $previous + 1, [System.StringComparison]::Ordinal)
        Assert-True ($index -ge 0) "$Label is missing: $needle"
        Assert-True ($index -gt $previous) "$Label is out of order at: $needle"
        $previous = $index
    }
}

$buildDistAst = Get-ScriptAst $buildDistPath
$buildReleaseAst = Get-ScriptAst $buildReleasePath
$buildPortableAst = Get-ScriptAst $buildPortablePath
$testFullAst = Get-ScriptAst $testFullPath

# Import only the pure jobs selector, never the full test gate or its imports.
$jobsDefinitions = @($testFullAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Get-MivTestBuildJobs'
}, $true))
Assert-True ($jobsDefinitions.Count -eq 1) 'full-test jobs selector is missing or ambiguous'
. ([scriptblock]::Create($jobsDefinitions[0].Extent.Text))
$buildJobsCases = @(
    @{ Value = $null; Expected = 8 },
    @{ Value = '4'; Expected = 4 },
    @{ Value = '8'; Expected = 8 },
    @{ Value = '24'; Expected = 8 },
    @{ Value = '0'; Expected = 8 },
    @{ Value = '-1'; Expected = 8 },
    @{ Value = 'abc'; Expected = 8 },
    @{ Value = ''; Expected = 8 },
    @{ Value = '999999999999999999999'; Expected = 8 }
)
foreach ($case in $buildJobsCases) {
    $actual = Get-MivTestBuildJobs $case.Value
    Assert-True ($actual -eq $case.Expected) "wrong build jobs for '$($case.Value)': $actual"
}

$buildDist = Get-Content -LiteralPath $buildDistPath -Raw -Encoding UTF8
$buildRelease = Get-Content -LiteralPath $buildReleasePath -Raw -Encoding UTF8
$buildPortable = Get-Content -LiteralPath $buildPortablePath -Raw -Encoding UTF8
$testFull = Get-Content -LiteralPath $testFullPath -Raw -Encoding UTF8

Assert-True ($buildDist.Contains('[switch] $PreserveRuntime')) 'build-dist lacks -PreserveRuntime'
Assert-True ($buildRelease.Contains('[switch] $PreserveRuntime')) 'build-release lacks -PreserveRuntime'
Assert-True ($buildPortable.Contains('[switch] $PreserveRuntime')) 'build-portable lacks -PreserveRuntime'
Assert-True ($buildPortable.Contains('[switch] $KeepRunning')) 'build-portable lacks -KeepRunning'
Assert-True ($testFull.Contains('[switch] $SuppressCrashDialogs')) 'test-full lacks -SuppressCrashDialogs'

$distResidentGuards = @($buildDistAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Clauses[0].Item1.Extent.Text -eq '$running.Count -gt 0'
}, $true))
Assert-True ($distResidentGuards.Count -eq 1) 'build-dist resident guard is missing or ambiguous'
$distGuardBody = $distResidentGuards[0].Clauses[0].Item2.Extent.Text
Assert-True ($distGuardBody.Contains('throw $message')) 'build-dist resident guard does not fail before the gate/clean'

$releaseResidentGuards = @($buildReleaseAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Clauses[0].Item1.Extent.Text -eq '$PreserveRuntime -and $toKill.Count -gt 0'
}, $true))
Assert-True ($releaseResidentGuards.Count -eq 1) 'build-release preserve-runtime resident guard is missing or ambiguous'
$releaseGuardThen = $releaseResidentGuards[0].Clauses[0].Item2.Extent.Text
$releaseGuardElse = $releaseResidentGuards[0].ElseClause.Extent.Text
Assert-True ($releaseGuardThen.Contains('throw') -and -not $releaseGuardThen.Contains('Stop-Process')) 'build-release preserve-runtime branch can stop a process'
Assert-True ($releaseGuardElse.Contains('Stop-Process')) 'build-release default process-stop branch was removed'

$portableResidentGuards = @($buildPortableAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Clauses[0].Item1.Extent.Text -eq '$KeepRunning' -and
        $node.Extent.Text.Contains('Stop-Process -Id $entry.ProcessId')
}, $true))
Assert-True ($portableResidentGuards.Count -eq 1) 'build-portable preserve-runtime resident guard is missing or ambiguous'
$portableGuard = $portableResidentGuards[0]
Assert-True ($portableGuard.Clauses.Count -eq 2) 'build-portable process policy clauses are missing'
Assert-True ($portableGuard.Clauses[1].Item1.Extent.Text -eq '$PreserveRuntime -or (-not $SmokeTestScript -and -not $DebugAssertions)') 'portable query/no-stop condition changed'
$portableKeepRunningBody = $portableGuard.Clauses[0].Item2.Extent.Text
Assert-True (-not $portableKeepRunningBody.Contains('Stop-Process')) 'build-portable keep-running branch can stop a process'
$portablePreserveGuards = @($portableGuard.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Clauses[0].Item1.Extent.Text -eq '$PreserveRuntime'
}, $true))
Assert-True ($portablePreserveGuards.Count -eq 1) 'portable preserve decision missing'
$portablePreserveBody = $portablePreserveGuards[0].Clauses[0].Item2.Extent.Text
$portableDefaultBody = $portablePreserveGuards[0].ElseClause.Extent.Text
Assert-True ($portablePreserveBody.Contains('throw') -and -not $portablePreserveBody.Contains('Stop-Process')) 'build-portable preserve-runtime branch can stop a process'
Assert-True ($portableDefaultBody.Contains('Stop-Process')) 'build-portable default process-stop branch was removed'
Assert-True ($buildPortable.Contains('if ($KeepRunning -and $PreserveRuntime)')) 'build-portable does not reject conflicting process policies'

$cacheGuards = @($buildReleaseAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Clauses[0].Item1.Extent.Text -eq '$PreserveRuntime' -and
        $node.Extent.Text.Contains('removed stale extracted VST3 bridge cache')
}, $true))
Assert-True ($cacheGuards.Count -eq 1) 'build-release VST3 cache guard is missing or ambiguous'
$cacheGuardThen = $cacheGuards[0].Clauses[0].Item2.Extent.Text
$cacheGuardElse = $cacheGuards[0].ElseClause.Extent.Text
Assert-True (-not $cacheGuardThen.Contains('Remove-Item')) 'preserve-runtime cache branch deletes APPDATA state'
Assert-True ($cacheGuardElse.Contains('Remove-Item -LiteralPath $path')) 'default VST3 cache invalidation was removed'

Assert-OrderedText $buildDist @(
    'if ($sign)',
    'Assert-MivSignReady',
    "if (`$running.Count -gt 0)",
    "if (`$PreserveRuntime) { `$testArgs += '-SuppressCrashDialogs' }",
    '& cargo clean --release --target-dir $workspaceTargetDir -p mimageviewer',
    '& cargo clean --release --target-dir $portableTargetDir',
    "if (`$PreserveRuntime) { `$releaseArgs += '-PreserveRuntime' }",
    "& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path `$scripts 'build-release.ps1')",
    "& `$isccPath (Join-Path `$repoRoot 'installer\mimageviewer.iss')",
    "Invoke-MivSign -Files @(`$setupExe) -Verify",
    "if (`$PreserveRuntime) { `$portableArgs += '-PreserveRuntime' }",
    "& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path `$scripts 'build-portable.ps1')"
) 'build-dist gate/clean/build/sign/package flow'

Assert-OrderedText $buildRelease @(
    'if ($Sign)',
    'Assert-MivSignReady',
    'if ($PreserveRuntime -and $toKill.Count -gt 0)',
    'Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop',
    '& cmake -S $vst3SourceDir',
    '& cmake --build $vst3BuildDir',
    'Invoke-MivSign -Files $vendorEmbedTargets',
    '$coreExit = Invoke-ReleaseCargo -Args $coreCmd',
    '$remoteExit = Invoke-ReleaseCargo -Args $remoteCmd',
    '$epubWorkerExit = Invoke-ReleaseCargo -Args $epubWorkerCmd',
    '$mcpExit = Invoke-ReleaseCargo -Args $mcpCmd',
    '$musicvideoExit = Invoke-ReleaseCargo -Args $musicvideoCmd',
    '$browserHostExit = Invoke-ReleaseCargo -Args $browserHostCmd',
    'Invoke-MivSign -Files $launcherEmbedExecutables',
    '$launcherExit = Invoke-ReleaseCargo -Args $launcherCmd',
    'Invoke-MivSign -Files @($releaseExe) -Verify',
    'if ($PreserveRuntime)',
    'Remove-Item -LiteralPath $path -Force -ErrorAction Stop'
) 'build-release process/build/sign/cache flow'

Assert-OrderedText $buildPortable @(
    'if ($KeepRunning -and $PreserveRuntime)',
    'if ($Sign)',
    'Assert-MivSignReady',
    'if ($KeepRunning)',
    '& cargo build --release --bin mimageviewer-core',
    '& cargo build --release -p mimageviewer-remote --bin mimageviewer-remote',
    '& cargo build --release -p epub-pdf-worker --bin mimageviewer-epub-pdf',
    '& cargo build --release -p mimageviewer-mcp --bin mimageviewer-mcp',
    '& cargo build --release -p musicvideo-editor --bin mimageviewer-musicvideo',
    '& cargo build --release -p mimageviewer-browser-host --bin mimageviewer-browser-host',
    'Remove-Item -LiteralPath $pkgDir -Recurse -Force',
    'Invoke-MivSign -Files $portablePe -Verify',
    "Compress-Archive -Path (Join-Path `$pkgDir '*')"
) 'build-portable process/build/package/sign flow'

# Item 13: callers use one selector and one canonical list of eight exact names.
$policyPath = Join-Path $PSScriptRoot 'build-process-policy.ps1'
$policyAst = Get-ScriptAst $policyPath
$nameDefinitions = @($policyAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Get-MivBuildProcessNames'
}, $true))
Assert-True ($nameDefinitions.Count -eq 1) 'shared process-name list missing or ambiguous'
. ([scriptblock]::Create($nameDefinitions[0].Extent.Text))
$names = @(Get-MivBuildProcessNames)
$expectedNames = @('mimageviewer', 'mimageviewer-mcp', 'mimageviewer-browser-host', 'mimageviewer-core',
    'mimageviewer-remote', 'mimageviewer-epub-pdf', 'mimageviewer-vst3-host', 'mimageviewer-susie32')
Assert-True ($names.Count -eq 8 -and @($expectedNames | Where-Object { $_ -cnotin $names }).Count -eq 0) 'shared list must contain all eight exact names'
foreach ($ast in @($buildDistAst, $buildReleaseAst, $buildPortableAst)) {
    $calls = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Select-MivBuildProcesses'
    }, $true))
    Assert-True ($calls.Count -eq 1) 'build script must call the shared selector once'
}
$shell = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'build-release.sh') -Raw -Encoding UTF8
Assert-True ($shell.Contains('Select-MivBuildProcesses') -and $shell -notmatch 'taskkill\s+//IM') 'shell must use shared selection and PID-only stopping'
$portableStops = @($buildPortableAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Stop-Process'
}, $true))
Assert-True ($portableStops.Count -gt 0) 'portable process stop missing'
foreach ($stop in $portableStops) {
    foreach ($build in @($buildPortableAst.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'cargo'
    }, $true))) {
        Assert-True ($stop.Extent.EndOffset -lt $build.Extent.StartOffset) 'portable stop must precede every cargo build'
    }
}
Assert-True ($buildDist.Contains('-p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor -p mimageviewer-browser-host -p mimageviewer-launcher')) 'workspace clean omits MCP'
Assert-True ($buildDist.Contains('--target-dir $portableTargetDir -p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp')) 'portable clean omits MCP'
Assert-True ($buildDist.Contains("(Join-Path `$releaseDir 'mimageviewer-epub-pdf.exe')")) 'final PE list omits EPUB worker'
Assert-True ($buildRelease.Contains('$releaseEpubWorkerExe') -and
    $buildRelease.Contains('Invoke-MivSign -Files $launcherEmbedExecutables')) 'EPUB worker is not signed before embedding'
Assert-True ($buildPortable.Contains("@{ src = `$epubWorkerExe; dst = 'mimageviewer-epub-pdf.exe' }")) 'portable copy omits EPUB worker'
Assert-True ($buildPortable.Contains("'mimageviewer-epub-pdf.exe'")) 'portable signing list omits EPUB worker'
Assert-True ($buildDist.Contains("(Join-Path `$releaseDir 'mimageviewer-mcp.exe')")) 'final PE list omits MCP'
Assert-True ($buildRelease.Contains('$releaseMcpExe')) 'release PE/signing list omits MCP'
Assert-True ($buildPortable.Contains("@{ src = `$mcpExe; dst = 'mimageviewer-mcp.exe' }")) 'portable copy omits MCP'
Assert-True ($buildPortable.Contains("'mimageviewer-mcp.exe',")) 'portable signing list omits MCP'
$releaseBuildCalls = @($buildReleaseAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'Invoke-ReleaseCargo'
}, $true))
Assert-True ($releaseBuildCalls.Count -eq 7) 'release must build six inner executables, then launcher'
$expectedReleasePaths = @('$releaseCoreExe', '$releaseRemoteExe', '$releaseEpubWorkerExe', '$releaseMcpExe', '$releaseMusicvideoExe', '$releaseBrowserHostExe', '$releaseExe')
for ($index = 0; $index -lt $releaseBuildCalls.Count; $index++) {
    Assert-True ($releaseBuildCalls[$index].Extent.Text.Contains('-ExpectedExecutable ' + $expectedReleasePaths[$index])) "release artifact path check missing/out of order at $index"
}
$portableBuildCalls = @($buildPortableAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'cargo'
}, $true))
Assert-True ($portableBuildCalls.Count -eq 6) 'portable must build six executables'
foreach ($call in $portableBuildCalls) {
    Assert-True ($call.Extent.Text.Contains('--target-dir $portableTargetDir')) 'portable companion escaped its isolated target'
}

Assert-True ($buildDist.Contains('& cargo clean --release --target-dir $portableTargetDir -p mimageviewer -p mimageviewer-remote -p epub-pdf-worker -p mimageviewer-mcp -p musicvideo-editor')) 'portable clean omits MCP or editor'
$cleanCalls = @($buildDistAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'cargo' -and $node.Extent.Text.StartsWith('& cargo clean ')
}, $true))
Assert-True ($cleanCalls.Count -eq 2) 'distribution must clean both output trees'
foreach ($clean in $cleanCalls) {
    Assert-True ($clean.Extent.Text.Contains('-p musicvideo-editor')) 'actual cargo clean omits editor'
}
Assert-True ($buildDist.Contains("(Join-Path `$releaseDir 'mimageviewer-musicvideo.exe')")) 'final PE list omits editor'
Assert-True ($buildRelease.Contains('$releaseMusicvideoExe')) 'release editor path is absent'
Assert-True ($buildPortable.Contains("@{ src = `$musicvideoExe; dst = 'mimageviewer-musicvideo.exe' }")) 'portable copy omits editor'

# browser818_bundle: all packaging routes must retain the sixth companion.
foreach ($clean in $cleanCalls) {
    Assert-True ($clean.Extent.Text.Contains('-p mimageviewer-browser-host')) 'browser818_bundle: clean omits browser host'
}
Assert-True ($buildDist.Contains("(Join-Path `$releaseDir 'mimageviewer-browser-host.exe')")) 'browser818_bundle: final PE list omits browser host'
Assert-True ($buildPortable.Contains("@{ src = `$browserHostExe; dst = 'mimageviewer-browser-host.exe' }")) 'browser818_bundle: portable copy omits browser host'
foreach ($case in @(
    @{ Ast = $buildReleaseAst; Variable = '$launcherEmbedExecutables'; Path = '$releaseBrowserHostExe' },
    @{ Ast = $buildReleaseAst; Variable = '$releasePe'; Path = '$releaseBrowserHostExe' },
    @{ Ast = $buildPortableAst; Variable = '$portablePe'; Path = 'mimageviewer-browser-host.exe' }
)) {
    $lists = @($case.Ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and
            $node.Left.Extent.Text -eq $case.Variable
    }, $true))
    Assert-True ($lists.Count -eq 1 -and $lists[0].Extent.Text.Contains($case.Path)) 'browser818_bundle: host missing from signing or PE checks'
}

foreach ($case in @(
    @{ Ast = $buildReleaseAst; Text = $buildRelease; Output = '$releaseMusicvideoExe' },
    @{ Ast = $buildDistAst; Text = $buildDist; Output = 'release\mimageviewer-musicvideo.exe' },
    @{ Ast = $buildPortableAst; Text = $buildPortable; Output = '$musicvideoExe' }
)) {
    $guards = @($case.Ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.CommandAst] -and
            $node.GetCommandName() -eq 'Assert-MivMusicvideoBuildOutputsIdle'
    }, $true))
    Assert-True ($guards.Count -eq 1 -and $guards[0].Extent.Text.Contains($case.Output)) 'editor output guard is missing'
    $stopLists = @($case.Ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and
            $node.Left.Extent.Text -in @('$stoppableProcessNames', '$runningNames', '$appDataProcessNames')
    }, $true))
    foreach ($list in $stopLists) {
        Assert-True (-not $list.Extent.Text.Contains('mimageviewer-musicvideo')) 'editor must not enter viewer process handling'
    }
    foreach ($action in @($case.Ast.FindAll({
        param($node)
        $parent = $node.Parent
        while ($parent) {
            if ($parent -is [System.Management.Automation.Language.FunctionDefinitionAst]) { return $false }
            $parent = $parent.Parent
        }
        $node -is [System.Management.Automation.Language.CommandAst] -and
            $node.GetCommandName() -in @('Stop-Process', 'cargo', 'powershell', 'Remove-Item') -and
            $node.Extent.Text -match 'Stop-Process|cargo clean|cargo build|test-full.ps1|Remove-Item -LiteralPath \$pkgDir'
    }, $true))) {
        Assert-True ($guards[0].Extent.StartOffset -lt $action.Extent.StartOffset) 'editor guard runs after a destructive or expensive step'
    }
}

foreach ($case in @(
    @{ Ast = $buildReleaseAst; Variable = '$launcherEmbedExecutables'; Path = '$releaseMusicvideoExe' },
    @{ Ast = $buildReleaseAst; Variable = '$releasePe'; Path = '$releaseMusicvideoExe' },
    @{ Ast = $buildPortableAst; Variable = '$portablePe'; Path = 'mimageviewer-musicvideo.exe' }
)) {
    $lists = @($case.Ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and
            $node.Left.Extent.Text -eq $case.Variable
    }, $true))
    Assert-True ($lists.Count -eq 1 -and $lists[0].Extent.Text.Contains($case.Path)) 'editor is missing from signing or PE inputs'
}

Assert-OrderedText $testFull @(
    'public static extern uint SetErrorMode(uint mode);',
    'public static extern uint GetErrorMode();',
    '$effectiveMode = [MivTestErrorMode]::GetErrorMode()',
    '& cargo nextest --version',
    '& cargo clippy --locked --all-targets',
    "`$warningResult = Invoke-MivTool `$pythonCommand (`$pythonPrefix + @('scripts/check_rust_warnings.py')) `$repoRoot",
    '& cargo check --locked --bin mimageviewer-core --features portable',
    '& cargo nextest run --workspace --features pack-build-tools @nextestArgs',
    '& cargo test --workspace --features pack-build-tools --doc --no-fail-fast',
    '& cargo nextest run --manifest-path vendor/egui/Cargo.toml --lib @nextestArgs',
    '& cargo nextest run --manifest-path vendor/epaint/Cargo.toml --features default_fonts,color_fonts --lib @nextestArgs',
    '& cargo nextest run --manifest-path vendor/egui-winit/Cargo.toml --lib @nextestArgs',
    '& cargo nextest run --manifest-path vendor/egui-wgpu/Cargo.toml --features winit --lib @nextestArgs',
    '& cargo nextest run --manifest-path vendor/eframe/Cargo.toml --no-default-features --features default_fonts,wgpu --lib @nextestArgs',
    '& cargo nextest run --manifest-path vendor/eframe/Cargo.toml --no-default-features --features default_fonts,glow --lib @nextestArgs',
    '[void][MivTestErrorMode]::SetErrorMode($modeBefore)',
    '$restoredMode = [MivTestErrorMode]::GetErrorMode()',
    'exit $gateExit'
) 'test-full error-mode/test/restore flow'

$tempRoot = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd('\')
$testRoot = Join-Path $tempRoot ("miv-release-build-safety-{0}" -f [guid]::NewGuid().ToString('N'))
$testRootFull = [System.IO.Path]::GetFullPath($testRoot).TrimEnd('\')
Assert-True ($testRootFull.StartsWith(($tempRoot + '\'), [System.StringComparison]::OrdinalIgnoreCase)) 'temporary test root escaped the OS temp directory'
New-Item -ItemType Directory -Path $testRootFull | Out-Null

try {
    $fakeCargo = Join-Path $testRootFull 'cargo.exe'
    $fakeCargoSource = @'
using System;
using System.IO;
using System.Runtime.InteropServices;

public static class MivFakeCargo
{
    [DllImport("kernel32.dll")]
    public static extern uint GetErrorMode();

    public static int Main(string[] args)
    {
        string interpreter = Path.GetFileNameWithoutExtension(Environment.GetCommandLineArgs()[0]);
        if (interpreter != "cargo")
        {
            bool launcher = interpreter == "py";
            if (launcher != (args.Length > 0 && args[0] == "-3")) return 98;
            int offset = launcher ? 1 : 0;
            if (args.Length > offset && args[offset] == "-c")
            {
                if (args.Length != offset + 2 || args[offset + 1] != "import sys; sys.exit(sys.version_info < (3, 10))") return 97;
                if (Environment.GetEnvironmentVariable("MIV_FAKE_PYTHON_STDERR") == "1") Console.Error.WriteLine("Python probe warning");
                File.AppendAllText(Environment.GetEnvironmentVariable("MIV_FAKE_PYTHON_LOG"), interpreter + Environment.NewLine);
                return interpreter == Environment.GetEnvironmentVariable("MIV_FAKE_PYTHON_AVAILABLE") ? 0 : 127;
            }
            if (interpreter != Environment.GetEnvironmentVariable("MIV_FAKE_PYTHON_AVAILABLE")) return 96;
            if (args.Length != offset + 1 || args[offset] != "scripts/check_rust_warnings.py") return 99;
        }
        // DLL staging needs metadata, but only test-gate children belong in
        // the stage log and failure indices checked below.
        if (args.Length > 0 && args[0] == "metadata")
        {
            Console.OutputEncoding = new System.Text.UTF8Encoding(false);
            Console.WriteLine(Environment.GetEnvironmentVariable("MIV_FAKE_CARGO_METADATA"));
            return 0;
        }
        string log = Environment.GetEnvironmentVariable("MIV_FAKE_CARGO_LOG");
        int call = File.Exists(log) ? File.ReadAllLines(log).Length + 1 : 1;
        uint mode = GetErrorMode();
        File.AppendAllText(log, String.Format("call={0};mode=0x{1:X8};jobs={2};tool={5};args={3}{4}", call, mode, Environment.GetEnvironmentVariable("CARGO_BUILD_JOBS"), String.Join(" ", args), Environment.NewLine, interpreter));
        int failCall;
        int failCode;
        Int32.TryParse(Environment.GetEnvironmentVariable("MIV_FAKE_CARGO_FAIL_CALL"), out failCall);
        Int32.TryParse(Environment.GetEnvironmentVariable("MIV_FAKE_CARGO_FAIL_CODE"), out failCode);
        return call == failCall ? failCode : 0;
    }
}
'@
    $fakeCargoSourcePath = Join-Path $testRootFull 'cargo.cs'
    [System.IO.File]::WriteAllText($fakeCargoSourcePath, $fakeCargoSource, (New-Object System.Text.UTF8Encoding($false)))
    $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    if (-not (Test-Path -LiteralPath $csc -PathType Leaf)) {
        $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework\v4.0.30319\csc.exe'
    }
    Assert-True (Test-Path -LiteralPath $csc -PathType Leaf) 'C# compiler not found for the native child stub'
    & $csc /nologo /target:exe "/out:$fakeCargo" $fakeCargoSourcePath
    Assert-True ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $fakeCargo -PathType Leaf)) 'failed to compile the native child stub'

    foreach ($name in @('python3', 'python', 'py')) {
        Copy-Item -LiteralPath $fakeCargo -Destination (Join-Path $testRootFull ($name + '.exe'))
    }

    $stubRunner = Join-Path $testRootFull 'run-test-full-with-stub.ps1'
    $stubRunnerSource = @'
[CmdletBinding()]
param(
    [string] $TestFull,
    [string] $FakeCargo,
    [string] $CargoLog,
    [int] $FailCall,
    [int] $FailCode,
    [string] $PythonAvailable = 'python3',
    [switch] $MissingPython3,
    [switch] $PythonStderr,
    [AllowEmptyString()] [string] $BuildJobs = '',
    [switch] $SuppressCrashDialogs
)

$ErrorActionPreference = 'Stop'
$stubDir = Split-Path -Parent $FakeCargo
if ($MissingPython3) {
    # Truly absent command, not an executable returning 127. PATH stays isolated.
    $commandDir = Join-Path $stubDir ('missing-python-' + [guid]::NewGuid().ToString('N'))
    [void] [IO.Directory]::CreateDirectory($commandDir)
    foreach ($name in @('cargo', 'python', 'py')) {
        Copy-Item -LiteralPath (Join-Path $stubDir ($name + '.exe')) -Destination $commandDir
    }
    $FakeCargo = Join-Path $commandDir 'cargo.exe'
    $stubDir = $commandDir
}
$env:PATH = $stubDir
# Functions/aliases must never be used as Python applications or reuse stale exits.
function python3 { throw 'Python function must not run' }
Set-Alias python python3
$env:MIV_FAKE_PYTHON_STDERR = if ($PythonStderr) { '1' } else { '0' }
$expectedCargo = [System.IO.Path]::GetFullPath($FakeCargo)
$cargoCommands = @(Get-Command cargo -CommandType Application -ErrorAction Stop)
if ($cargoCommands.Count -ne 1) {
    throw "[stub-runner] expected exactly one resolved cargo command, found $($cargoCommands.Count)"
}
$resolvedCargo = [System.IO.Path]::GetFullPath($cargoCommands[0].Source)
if (-not $resolvedCargo.Equals($expectedCargo, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "[stub-runner] refusing non-stub Cargo: $resolvedCargo (expected $expectedCargo)"
}
Write-Host "[stub-runner] cargo=$resolvedCargo"

$env:MIV_FAKE_PYTHON_AVAILABLE = $PythonAvailable
$env:MIV_FAKE_PYTHON_LOG = $CargoLog + '.python'
$env:MIV_FAKE_CARGO_LOG = $CargoLog
$env:MIV_FAKE_CARGO_METADATA = @{
    target_directory = [System.IO.Path]::GetFullPath((Join-Path $stubDir 'target'))
} | ConvertTo-Json -Compress
$env:MIV_FAKE_CARGO_FAIL_CALL = $FailCall.ToString()
$env:MIV_FAKE_CARGO_FAIL_CODE = $FailCode.ToString()
[Environment]::SetEnvironmentVariable('CARGO_BUILD_JOBS', $BuildJobs, 'Process')
$buildJobsBefore = [Environment]::GetEnvironmentVariable('CARGO_BUILD_JOBS', 'Process')
if ($SuppressCrashDialogs) {
    & $TestFull -SuppressCrashDialogs
} else {
    & $TestFull
}
$gateExit = $LASTEXITCODE
$buildJobsAfter = [Environment]::GetEnvironmentVariable('CARGO_BUILD_JOBS', 'Process')
if ($buildJobsAfter -cne $buildJobsBefore) {
    throw "[stub-runner] CARGO_BUILD_JOBS was not restored: '$buildJobsBefore' -> '$buildJobsAfter'"
}
Write-Host '[stub-runner] CARGO_BUILD_JOBS restored after direct invocation'
exit $gateExit
'@
    [System.IO.File]::WriteAllText($stubRunner, $stubRunnerSource, (New-Object System.Text.UTF8Encoding($false)))

    $baselineLog = Join-Path $testRootFull 'baseline.log'
    $baselineOutput = @(& powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $stubRunner -TestFull $testFullPath -FakeCargo $fakeCargo -CargoLog $baselineLog -FailCall 0 -FailCode 0 2>&1)
    $baselineExit = $LASTEXITCODE
    Assert-True ($baselineExit -eq 0) "test-full default success stub returned $baselineExit; output: $($baselineOutput -join ' | ')"
    $baselineCalls = @(Get-Content -LiteralPath $baselineLog -Encoding UTF8)
    Assert-True ($baselineCalls.Count -eq 14) "test-full default path invoked cargo $($baselineCalls.Count) times"
    Assert-True (($baselineOutput -join "`n").Contains('[stub-runner] CARGO_BUILD_JOBS restored after direct invocation')) 'unset build jobs did not survive direct invocation'
    Assert-True (-not (($baselineOutput -join "`n").Contains('crash-dialog suppression active'))) 'test-full default path enabled crash-dialog suppression'

    $successLog = Join-Path $testRootFull 'success.log'
    $successOutput = @(& powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $stubRunner -TestFull $testFullPath -FakeCargo $fakeCargo -CargoLog $successLog -FailCall 0 -FailCode 0 -SuppressCrashDialogs 2>&1)
    $successExit = $LASTEXITCODE
    Assert-True ($successExit -eq 0) "test-full success stub returned $successExit; output: $($successOutput -join ' | ')"
    $successCalls = @(Get-Content -LiteralPath $successLog -Encoding UTF8)
    Assert-True ($successCalls.Count -eq 14) "test-full success path invoked cargo $($successCalls.Count) times"
    Assert-True ((@($successCalls | Where-Object { $_ -notmatch 'mode=0x[0-9A-Fa-f]{7}[37BFbf];' })).Count -eq 0) 'a success-path cargo child did not inherit both error-mode bits'
    Assert-True (($successOutput -join "`n").Contains('[test-full] process error mode restored:')) 'test-full success path did not report error-mode restoration'

    # Real gate, fake Cargo/Python only: every stage inherits the bounded value, and
    # direct & invocation restores the caller's original value after exit.
    for ($caseIndex = 0; $caseIndex -lt $buildJobsCases.Count; $caseIndex++) {
        $case = $buildJobsCases[$caseIndex]
        $jobsLog = Join-Path $testRootFull "jobs-$caseIndex.log"
        $jobsArguments = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $stubRunner,
            '-TestFull', $testFullPath, '-FakeCargo', $fakeCargo, '-CargoLog', $jobsLog,
            '-FailCall', '0', '-FailCode', '0')
        # powershell.exe -File cannot reliably pass an empty string; the
        # runner's empty default models unset/empty environment on Windows 5.1.
        if (-not [string]::IsNullOrEmpty($case.Value)) { $jobsArguments += @('-BuildJobs', $case.Value) }
        $jobsOutput = @(& powershell @jobsArguments 2>&1)
        $jobsExit = $LASTEXITCODE
        $jobsText = $jobsOutput -join "`n"
        Assert-True ($jobsExit -eq 0) "build jobs '$($case.Value)' failed: $jobsText"
        $jobsCalls = @(Get-Content -LiteralPath $jobsLog -Encoding UTF8)
        Assert-True ($jobsCalls.Count -eq 14) "build jobs '$($case.Value)' omitted a gate stage"
        foreach ($call in $jobsCalls) {
            Assert-True ($call.Contains(";jobs=$($case.Expected);")) "wrong child build jobs: $call"
        }
        Assert-True ($jobsText.Contains("[test-full] build concurrency: CARGO_BUILD_JOBS=$($case.Expected)")) 'effective jobs were not printed'
        Assert-True ($jobsText.Contains('[stub-runner] CARGO_BUILD_JOBS restored after direct invocation')) 'success path did not restore build jobs'
        if ($case.Value -in @('0', '-1', 'abc', '999999999999999999999')) {
            Assert-True ($jobsText.Contains('is not a positive integer; using')) 'invalid jobs were silently replaced'
        }
    }

    $expectedStages = @(
        'nextest --version',
        'clippy --locked --all-targets',
        'scripts/check_rust_warnings.py',
        'check --locked --bin mimageviewer-core --features portable',
        'test --locked -p viewer_context_audit',
        'run --locked -p viewer_context_audit',
        'nextest run --workspace --features pack-build-tools',
        'test --workspace --features pack-build-tools --doc --no-fail-fast',
        'nextest run --manifest-path vendor/egui/Cargo.toml --lib',
        'nextest run --manifest-path vendor/epaint/Cargo.toml --features default_fonts,color_fonts --lib',
        'nextest run --manifest-path vendor/egui-winit/Cargo.toml --lib',
        'nextest run --manifest-path vendor/egui-wgpu/Cargo.toml --features winit --lib',
        'nextest run --manifest-path vendor/eframe/Cargo.toml --no-default-features --features default_fonts,wgpu --lib',
        'nextest run --manifest-path vendor/eframe/Cargo.toml --no-default-features --features default_fonts,glow --lib'
    )
    for ($i = 0; $i -lt $expectedStages.Count; $i++) {
        Assert-True ($successCalls[$i].Contains('args=' + $expectedStages[$i])) "wrong gate stage $i"
        if ($expectedStages[$i].StartsWith('nextest run ')) {
            Assert-True ($successCalls[$i].Contains('--config-file ' + (Join-Path $repoRoot '.config/nextest.toml'))) "stage $i does not use root nextest config"
            Assert-True ($successCalls[$i].EndsWith('--profile default --ignore-default-filter --run-ignored default --retries 0 --no-fail-fast --no-tests fail')) "stage $i can omit tests or retry"
        }
    }
    # Probe order and py -3 fallback, including missing/old/Store-alias Python.
    foreach ($pythonCase in @(
        @{ Name = 'python3'; Available = 'python3'; Flags = @(); Probes = 'python3' },
        @{ Name = 'python'; Available = 'python'; Flags = @(); Probes = 'python3,python' },
        @{ Name = 'py'; Available = 'py'; Flags = @(); Probes = 'python3,python,py' },
        @{ Name = 'none'; Available = 'none'; Flags = @(); Probes = 'python3,python,py' },
        @{ Name = 'missing'; Available = 'python'; Flags = @('-MissingPython3'); Probes = 'python' },
        @{ Name = 'stderr'; Available = 'python3'; Flags = @('-PythonStderr'); Probes = 'python3' }
    )) {
        $available = $pythonCase.Available
        $pythonFlags = $pythonCase.Flags
        $probeLog = Join-Path $testRootFull ("probe-$($pythonCase.Name).log")
        $probeOutput = @(& powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $stubRunner -TestFull $testFullPath -FakeCargo $fakeCargo -CargoLog $probeLog -FailCall 0 -FailCode 0 -PythonAvailable $available -SuppressCrashDialogs @pythonFlags 2>&1)
        $probeExit = $LASTEXITCODE
        $probeCalls = @(Get-Content -LiteralPath $probeLog -Encoding UTF8)
        $probes = @(Get-Content -LiteralPath ($probeLog + '.python') -Encoding UTF8)
        Assert-True (($probes -join ',') -eq $pythonCase.Probes) "wrong Python probe order: $probes"
        if ($available -eq 'none') {
            Assert-True ($probeExit -eq 1 -and $probeCalls.Count -eq 2) 'missing Python did not stop before portable/tests'
            Assert-True (($probeOutput -join "`n").Contains('Python 3.10+ is required')) 'missing Python diagnostic absent'
        } else {
            Assert-True ($probeExit -eq 0 -and $probeCalls.Count -eq 14) "Python fallback failed: $available"
            Assert-True ($probeCalls[2].Contains(";tool=$available;")) 'warning gate did not use the selected Python executable'
            $expectedPythonArgs = if ($available -eq 'py') { '-3 scripts/check_rust_warnings.py' } else { 'scripts/check_rust_warnings.py' }
            Assert-True ($probeCalls[2].EndsWith('args=' + $expectedPythonArgs)) 'warning gate Python arguments changed'
        }
    }
    # Every stage, including missing nextest and doctests, must stop the gate.
    foreach ($failCall in 1..14) {
        $failureLog = Join-Path $testRootFull "failure-$failCall.log"
        $failureOutput = @(& powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $stubRunner -TestFull $testFullPath -FakeCargo $fakeCargo -CargoLog $failureLog -FailCall $failCall -FailCode 37 -BuildJobs '24' -SuppressCrashDialogs 2>&1)
        $failureExit = $LASTEXITCODE
        Assert-True ($failureExit -eq 37) "stage $failCall did not preserve failing cargo exit 37 (actual $failureExit); output: $($failureOutput -join ' | ')"
        $failureCalls = @(Get-Content -LiteralPath $failureLog -Encoding UTF8)
        Assert-True ($failureCalls.Count -eq $failCall) "test-full retried or continued after stage $failCall failure (cargo calls: $($failureCalls.Count))"
        Assert-True ((@($failureCalls | Where-Object { $_ -notmatch 'mode=0x[0-9A-Fa-f]{7}[37BFbf];' })).Count -eq 0) 'a failure-path cargo child did not inherit both error-mode bits'
        Assert-True (($failureOutput -join "`n").Contains('[test-full] process error mode restored:')) 'test-full failure path did not report error-mode restoration'
        Assert-True (($failureOutput -join "`n").Contains('[stub-runner] CARGO_BUILD_JOBS restored after direct invocation')) 'failure path did not restore build jobs'
        foreach ($call in $failureCalls) {
            Assert-True ($call.Contains(';jobs=8;')) "failure path child escaped build jobs cap: $call"
        }
        if ($failCall -eq 1) {
            Assert-True (($failureOutput -join "`n").Contains('cargo install cargo-nextest --locked')) 'missing nextest did not print installation instructions'
        }
    }
} finally {
    $resolvedTestRoot = [System.IO.Path]::GetFullPath($testRootFull).TrimEnd('\')
    Assert-True ($resolvedTestRoot.Equals($testRootFull, [System.StringComparison]::OrdinalIgnoreCase)) 'temporary cleanup target changed'
    Assert-True ($resolvedTestRoot.StartsWith(($tempRoot + '\'), [System.StringComparison]::OrdinalIgnoreCase)) 'refusing temporary cleanup outside the OS temp directory'
    if (Test-Path -LiteralPath $resolvedTestRoot) {
        Remove-Item -LiteralPath $resolvedTestRoot -Recurse -Force
    }
}

Write-Host '[release-build-safety-test] caller/ordering/stub checks PASS (9 jobs selector cases; 31 gate runs: 2 success, 9 jobs, 6 Python, 14 stage failures)'
& (Join-Path $PSScriptRoot 'test-build-process-policy.ps1') -PowerShellOnly:$PowerShellOnly

Write-Host '[release-build-safety-test] PASS'
$global:LASTEXITCODE = 0
