# Script-only tests: execute extracted policy blocks with mocked process/build
# commands. No product, real process stop, Cargo build, signing, or APPDATA I/O.
[CmdletBinding()]
param([switch] $PowerShellOnly)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$policyScriptRoot = $PSScriptRoot
$DebugAssertions = $false
. (Join-Path $PSScriptRoot 'build-process-policy.ps1')

function Assert-Policy {
    param([bool] $Condition, [string] $Message)
    if (-not $Condition) { throw "[build-process-policy-test] $Message" }
}
function Read-PolicyAst {
    param([string] $Name)
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $Name), [ref] $tokens, [ref] $errors)
    Assert-Policy ($errors.Count -eq 0) "parse failed: $Name"
    return $ast
}
function Find-PolicyAssignment {
    param($Ast, [string] $Name)
    $matches = @($Ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.AssignmentStatementAst] -and
            $node.Left.Extent.Text -eq ('$' + $Name)
    }, $true))
    Assert-Policy ($matches.Count -eq 1) "ambiguous assignment: $Name"
    return $matches[0].Extent.Text
}

$releaseAst = Read-PolicyAst 'build-release.ps1'
$portableAst = Read-PolicyAst 'build-portable.ps1'
$distAst = Read-PolicyAst 'build-dist.ps1'
$shell = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'build-release.sh') -Raw -Encoding UTF8
$script:policyProcesses = @()
$script:policyStopped = @()
$script:policyStopFailure = -1
function Get-Process {
    param($ErrorAction)
    return $script:policyProcesses
}
function Stop-Process {
    param([int] $Id, [switch] $Force, $ErrorAction)
    $script:policyStopped += $Id
    if ($Id -eq $script:policyStopFailure) { throw 'mock stop failure' }
}
function cargo {
    $script:policyBuildCalls++
    $script:policyCargoArguments = @($args)
    $global:LASTEXITCODE = $script:policyCargoExit
    return $script:policyCargoMessages
}
$script:policyCargoExit = 0
$script:policyCargoMessages = @()

# Fixed output preflight must be the first effective operation in both PS
# entry points. Execute only that prefix, then mocked stop/build sentinels.
$environmentNames = @('CARGO_TARGET_DIR', 'CARGO_BUILD_TARGET', 'CARGO_BUILD_TARGET_DIR', 'MIV_POLICY_LOG', 'MIV_CARGO_ARTIFACT_JSON', 'MIV_CARGO_EXPECTED', 'APPDATA', 'MIV_POLICY_QUERY_FAIL')
$savedEnvironment = @{}
foreach ($name in $environmentNames) {
    $savedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
    Remove-Item "Env:$name" -ErrorAction SilentlyContinue
}
$tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
$testRoot = Join-Path $tempRoot ('miv-build-policy-' + [guid]::NewGuid().ToString('N'))
Assert-Policy ($testRoot.StartsWith($tempRoot + '\', [StringComparison]::OrdinalIgnoreCase)) 'temp path escaped'
New-Item -ItemType Directory -Path $testRoot | Out-Null
try {
    foreach ($ast in @($releaseAst, $distAst)) {
        $preflight = @($ast.FindAll({
            param($node)
            $node -is [Management.Automation.Language.CommandAst] -and
                $node.GetCommandName() -eq 'Assert-MivReleaseOutputContract'
        }, $true))
        Assert-Policy ($preflight.Count -eq 1) 'missing output preflight'
        $statements = @($ast.EndBlock.Statements)
        Assert-Policy ($statements[0].Extent.Text -eq "`$ErrorActionPreference = 'Stop'") 'side effect before output preflight'
        Assert-Policy ($statements[1].Extent.Text.Contains("'build-output-safety.ps1'")) 'metadata guard import order changed'
        Assert-Policy ($statements[2].Extent.Text.StartsWith('Assert-MivFixedCargoOutput')) 'metadata guard must precede all process/build/sign operations'
        Assert-Policy ($statements[3].Extent.Text.Contains("'build-process-policy.ps1'")) 'policy import order changed'
        Assert-Policy ($statements[4].Extent.Text -eq $preflight[0].Extent.Text) 'argument preflight must precede all process/build/sign operations'
        # Metadata behavior is exercised with real disposable Cargo workspaces
        # by test-build-output-safety.ps1. Execute only the CLI policy here.
        $prefix = ($statements[@(0, 3, 4)] | ForEach-Object { $_.Extent.Text }) -join "`n"
        $prefix = $prefix.Replace('$PSScriptRoot', '$policyScriptRoot')
        if ($ast -eq $releaseAst) {
            foreach ($option in @('--target-dir', '--target', '--profile', '--out-dir', '--artifact-dir', '--config', '--message-format', '--unknown')) {
                foreach ($arguments in @(@($option, 'unexpected-output'), @($option + '=unexpected-output'))) {
                    $CargoArgs = $arguments
                    $script:policyStopped = @()
                    $script:policyBuildCalls = 0
                    $rejected = $false
                    $failureMessage = ''
                    try { Invoke-Expression $prefix; Stop-Process -Id 999; cargo build } catch {
                        $failureMessage = $_.Exception.Message
                        $rejected = $_.Exception.Message.Contains('release outputs are fixed')
                    }
                    Assert-Policy ($rejected -and $script:policyStopped.Count -eq 0 -and $script:policyBuildCalls -eq 0) "CLI override reached stop/build: $arguments; $failureMessage"
                }
            }
            $CargoArgs = @('--features', 'example')
            Invoke-Expression $prefix
            Assert-Policy ($CargoArgs.Count -eq 2 -and $CargoArgs[1] -eq 'example') 'ordinary Cargo args changed'
            foreach ($CargoArgs in @(
                @('--features=example'), @('--all-features'), @('--no-default-features'), @('--locked'),
                @('--frozen'), @('--offline'), @('-v'), @('--verbose'), @('-j', '2'), @('--jobs', '2')
            )) { Invoke-Expression $prefix }
            foreach ($CargoArgs in @(@('--features'), @('-j'), @('--jobs=2'), @('-j2'), @('--jobs', '--config'))) {
                $rejected = $false
                try { Invoke-Expression $prefix } catch { $rejected = $_.Exception.Message.Contains('release outputs are fixed') }
                Assert-Policy $rejected "invalid allow-list form accepted: $CargoArgs"
            }
        }
    }

    # Execute real selection/decision blocks with installed parent/child mocks,
    # exact build outputs, sibling outputs and inaccessible process paths.
    $releaseDir = Join-Path $repoRoot 'target\release'
    $portableSource = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'build-portable.ps1') -Raw -Encoding UTF8
    $portableStart = $portableSource.IndexOf('$portableTargetName =')
    $portableEnd = $portableSource.IndexOf('# ---------------------------------------------------------------------------', $portableStart)
    $portableSetup = $portableSource.Substring($portableStart, $portableEnd - $portableStart)
    $portableSetup = $portableSetup.Replace('$PSScriptRoot', '$policyScriptRoot')
    & {
        foreach ($SmokeTestScript in @($true, $false)) {
            foreach ($SkipBuild in @($true, $false)) {
                $version = 'fixture'
                Invoke-Expression $portableSetup
                $targetMcp = Join-Path $portableTargetDir 'release\mimageviewer-mcp.exe'
                Assert-Policy (($exactBuildOutputPaths -contains $targetMcp) -eq (-not $SkipBuild)) 'portable stop policy ignored whether it builds MCP'
                Assert-Policy ($exactBuildOutputPaths -contains (Join-Path $pkgDir 'mimageviewer.exe')) 'portable package executable is missing from exact output policy'
                Assert-Policy ($exactBuildOutputPaths -contains (Join-Path $pkgDir 'mimageviewer-mcp.exe')) 'portable package MCP is missing from exact output policy'
                $targetHost = Join-Path $portableTargetDir 'release\mimageviewer-browser-host.exe'
                Assert-Policy (($exactBuildOutputPaths -contains $targetHost) -eq (-not $SkipBuild)) 'browser818_bundle: portable host build stop policy changed'
                Assert-Policy ($exactBuildOutputPaths -contains (Join-Path $pkgDir 'mimageviewer-browser-host.exe')) 'browser818_bundle: portable package host is unprotected'
            }
        }
    }
    $invokeDefinition = @($releaseAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Invoke-ReleaseCargo'
    }, $true))
    Assert-Policy ($invokeDefinition.Count -eq 1) 'release Cargo wrapper missing'
    Invoke-Expression $invokeDefinition[0].Extent.Text
    foreach ($name in @('mimageviewer-core', 'mimageviewer-remote', 'mimageviewer-epub-pdf', 'mimageviewer-mcp', 'mimageviewer-musicvideo', 'mimageviewer-browser-host', 'mimageviewer')) {
        $expectedExecutable = Join-Path $releaseDir ($name + '.exe')
        foreach ($fresh in @($true, $false)) {
            $script:policyCargoMessages = @(@{ reason = 'compiler-artifact'; executable = $expectedExecutable; fresh = $fresh } | ConvertTo-Json -Compress)
            $result = Invoke-ReleaseCargo -Args @('build', '--release', '--bin', $name) -ExpectedExecutable $expectedExecutable
            Assert-Policy ($result -eq 0) "artifact accepted path failed: $name fresh=$fresh"
            Assert-Policy ($script:policyCargoArguments -contains '--message-format=json-render-diagnostics') 'Cargo artifact JSON was not requested'
            $script:policyCargoMessages = @(@{ reason = 'compiler-artifact'; executable = (Join-Path $testRoot ($name + '.exe')); fresh = $fresh } | ConvertTo-Json -Compress)
            $afterValidation = 0
            $rejected = $false
            try {
                Invoke-ReleaseCargo -Args @('build', '--release', '--bin', $name) -ExpectedExecutable $expectedExecutable | Out-Null
                $afterValidation++ # represents signing / next build / embedding
            } catch { $rejected = $_.Exception.Message.Contains('output mismatch') }
            Assert-Policy ($rejected -and $afterValidation -eq 0) "wrong artifact reached next stage: $name fresh=$fresh"
        }
    }
    $unicodeRoot = Join-Path $testRoot ([string][char]0x65E5 + [char]0x672C + [char]0x8A9E)
    $unicodeExecutable = Join-Path $unicodeRoot 'target\release\mimageviewer-mcp.exe'
    $script:policyCargoMessages = @(@{ reason = 'compiler-artifact'; executable = $unicodeExecutable; fresh = $true } | ConvertTo-Json -Compress)
    $originalEncoding = [Console]::OutputEncoding
    Assert-Policy ((Invoke-ReleaseCargo -Args @('build') -ExpectedExecutable $unicodeExecutable) -eq 0) 'Unicode artifact path was not preserved'
    Assert-Policy ([Console]::OutputEncoding.CodePage -eq $originalEncoding.CodePage) 'console encoding was not restored'
    $nativeCargoScript = Join-Path $testRoot 'native-cargo.py'
    [IO.File]::WriteAllText($nativeCargoScript, @'
import json, os, sys
sys.stdout.buffer.write((json.dumps({"reason": "compiler-artifact", "executable": os.environ["MIV_CARGO_EXPECTED"], "fresh": True}, ensure_ascii=False) + "\n").encode("utf-8"))
'@, (New-Object Text.UTF8Encoding($false)))
    $env:MIV_CARGO_EXPECTED = $unicodeExecutable
    $mockCargoFunction = (Get-Item Function:cargo).ScriptBlock
    try {
        Set-Item Function:script:cargo -Value { & python $nativeCargoScript }
        [Console]::OutputEncoding = [Text.Encoding]::GetEncoding(932)
        Assert-Policy ((Invoke-ReleaseCargo -Args @('build') -ExpectedExecutable $unicodeExecutable) -eq 0) 'native UTF-8 Cargo JSON path was corrupted under CP932'
        Assert-Policy ([Console]::OutputEncoding.CodePage -eq 932) 'native stdout test did not restore CP932'
    } finally {
        [Console]::OutputEncoding = $originalEncoding
        Set-Item Function:script:cargo -Value $mockCargoFunction
    }
    $script:policyCargoMessages = @('{"reason":"build-finished","success":true}')
    $rejected = $false
    try { Invoke-ReleaseCargo -Args @('build') -ExpectedExecutable $expectedExecutable | Out-Null }
    catch { $rejected = $_.Exception.Message.Contains('did not report') }
    Assert-Policy $rejected 'missing artifact accepted'
    $script:policyCargoExit = 37
    Assert-Policy ((Invoke-ReleaseCargo -Args @('build') -ExpectedExecutable $expectedExecutable) -eq 37) 'Cargo failure exit was lost'
    $script:policyCargoExit = 0
    $script:policyCargoMessages = @()

    # All subsequent CIM queries, including the actual shell query text, are mocks.
    $script:cimCalls = 0
    $script:cimFails = $false
    function Get-CimInstance {
        param([string] $ClassName, $ErrorAction)
        Assert-Policy ($ClassName -eq 'Win32_Process' -and $ErrorAction -eq 'Stop') 'snapshot query changed'
        $script:cimCalls++
        if ($script:cimFails) { throw 'mock CIM query failure' }
        return $script:policyProcesses
    }
    function taskkill { $script:policyTaskkills += [int] $args[1] }
    $script:policyTaskkills = @()
    function New-PolicyRow {
        param([int] $Id, [string] $Name, [string] $Path, [int] $Parent = 0,
            $At = ([datetime] '2026-12-03T10:00:00.1234567'))
        [pscustomobject]@{ Name = $Name; ProcessId = $Id; ParentProcessId = $Parent; CreationDate = $At; ExecutablePath = $Path }
    }
    function Get-PolicyIds {
        param([AllowEmptyCollection()][object[]] $Rows = @())
        return (($Rows | ForEach-Object { [int] $_.ProcessId } | Sort-Object -Unique) -join ',')
    }
    function Get-CallerContext {
        param($Ast)
        $contextNames = @(
            '$workspaceTargetDir', '$releaseDir', '$portableTargetDir', '$portableTargetName',
            '$releaseExe', '$releaseMcpExe', '$releaseBrowserHostExe', '$exactBuildOutputPaths',
            '$appDataRoot', '$workspaceVersion', '$version', '$runtimeDir', '$portableDir',
            '$coreExe', '$remoteExe', '$epubWorkerExe', '$mcpExe', '$browserHostExe', '$musicvideoExe',
            '$pkgName', '$distRoot', '$pkgDir'
        )
        $prefix = @()
        foreach ($statement in $Ast.EndBlock.Statements) {
            if (($statement -is [Management.Automation.Language.AssignmentStatementAst] -and $statement.Left.Extent.Text -eq '$processSelection') -or
                ($statement -is [Management.Automation.Language.IfStatementAst] -and $statement.Clauses[0].Item1.Extent.Text -eq '$KeepRunning')) { break }
            $prefix += $statement
        }
        $nodes = @($prefix | Where-Object {
            ($_ -is [Management.Automation.Language.AssignmentStatementAst] -and $_.Left.Extent.Text -in $contextNames) -or
            ($_ -is [Management.Automation.Language.IfStatementAst] -and
                ($_.Extent.Text.StartsWith('if ($DebugAssertions) { $portableTargetName') -or
                 $_.Extent.Text.StartsWith('if (-not $SkipBuild) { $exactBuildOutputPaths')))
        })
        Assert-Policy ($nodes.Count -gt 0) 'caller context missing'
        return (($nodes | ForEach-Object { $_.Extent.Text }) -join "`n")
    }
    $callerAsts = @{ release = $releaseAst; portable = $portableAst; dist = $distAst }
    $callerContexts = @{}
    $callerBlocks = @{}
    foreach ($caller in @('release', 'portable', 'dist')) {
        $ast = $callerAsts[$caller]
        $callerContexts[$caller] = Get-CallerContext $ast
        if ($caller -eq 'portable') {
            $nodes = @($ast.EndBlock.Statements | Where-Object {
                $_ -is [Management.Automation.Language.IfStatementAst] -and
                    $_.Clauses[0].Item1.Extent.Text -eq '$KeepRunning' -and $_.Extent.Text.Contains('Stop-Process')
            })
            Assert-Policy ($nodes.Count -eq 1) 'portable decision block missing'
            $callerBlocks[$caller] = $nodes[0].Extent.Text
        } else {
            $statements = @($ast.EndBlock.Statements)
            $start = -1
            $end = -1
            for ($i = 0; $i -lt $statements.Count; $i++) {
                $node = $statements[$i]
                if ($node -is [Management.Automation.Language.AssignmentStatementAst] -and
                    $node.Left.Extent.Text -eq '$processSelection') { $start = $i }
                if ($node -is [Management.Automation.Language.IfStatementAst] -and
                    $node.Clauses[0].Item1.Extent.Text -eq $(if ($caller -eq 'release') { '$PreserveRuntime -and $toKill.Count -gt 0' } else { '$running.Count -gt 0' })) { $end = $i }
            }
            Assert-Policy ($start -ge 0 -and $end -gt $start) "$caller decision boundary missing"
            $callerBlocks[$caller] = ($statements[$start..$end] | ForEach-Object { $_.Extent.Text }) -join "`n"
        }
    }
    function Invoke-CallerPolicy {
        param([string] $Caller, [object[]] $Rows, [switch] $PreserveRuntime, [switch] $SkipRustTests,
            [switch] $KeepRunning, [switch] $SmokeTestScript, [switch] $DebugAssertions, [switch] $SkipBuild)
        $script:policyProcesses = $Rows
        $script:policyStopped = @()
        $processSelection = $null
        $runtimeDir = $null
        $appDataRoot = $null
        Invoke-Expression $callerContexts[$Caller]
        $rejected = $false
        $message = ''
        try { Invoke-Expression $callerBlocks[$Caller] } catch { $rejected = $true; $message = $_.Exception.Message }
        [pscustomobject]@{ Selection = $processSelection; Stopped = @($script:policyStopped); Rejected = $rejected;
            Message = $message; Outputs = @($exactBuildOutputPaths); Runtime = $runtimeDir; AppData = $appDataRoot }
    }
    $env:APPDATA = 'C:\mock-appdata'
    $appRoot = Join-Path $env:APPDATA 'mimageviewer'
    $fixtureVersion = Get-MivWorkspaceVersion -RepoRoot $repoRoot
    $runtime = Join-Path $appRoot "runtime\$fixtureVersion"
    $oldRuntime = Join-Path $appRoot 'runtime\5.11.0'
    Assert-Policy ($fixtureVersion -ne '5.11.0') 'old-version fixture must differ from workspace'
    $bridge = Join-Path $appRoot 'vst3\hosts\hash\mimageviewer-vst3-host.exe'
    $susie = Join-Path $appRoot 'mimageviewer-susie32.exe'
    $installed = @(
        (New-PolicyRow 1 'mimageviewer-core' (Join-Path $oldRuntime 'mimageviewer-core.exe')),
        (New-PolicyRow 2 'mimageviewer-remote' (Join-Path $oldRuntime 'mimageviewer-remote.exe') 1),
        (New-PolicyRow 3 'mimageviewer-epub-pdf' (Join-Path $oldRuntime 'mimageviewer-epub-pdf.exe') 1),
        (New-PolicyRow 4 'mimageviewer-vst3-host' $bridge 1),
        (New-PolicyRow 5 'mimageviewer-susie32' $susie 1)
    )
    # Items 1, 5, 8: run the real caller context and decision, both stop/preserve modes.
    foreach ($caller in @('release', 'dist', 'portable')) {
        foreach ($preserve in @($false, $true)) {
            $result = Invoke-CallerPolicy $caller $installed -PreserveRuntime:$preserve
            Assert-Policy (-not $result.Rejected -and $result.Stopped.Count -eq 0 -and $result.Selection.Target.Count -eq 0) "$caller rejected/stopped installed old version: $($result.Message)"
            $same = @(New-PolicyRow 10 'mimageviewer-core' (Join-Path $runtime 'mimageviewer-core.exe'))
            $result = Invoke-CallerPolicy $caller $same -PreserveRuntime:$preserve
            Assert-Policy ((Get-PolicyIds $result.Selection.Target) -eq $(if ($caller -eq 'portable') { '' } else { '10' })) "$caller same-version context changed"
            Assert-Policy ($result.Rejected -eq ($caller -eq 'dist' -or ($caller -eq 'release' -and $preserve))) "$caller same-version decision changed"
            foreach ($name in @('mimageviewer-core', 'mimageviewer-remote', 'mimageviewer-epub-pdf', 'mimageviewer-vst3-host', 'mimageviewer-susie32')) {
                $rows = @((New-PolicyRow 20 'mimageviewer-core' (Join-Path $repoRoot 'target\debug\mimageviewer-core.exe')), (New-PolicyRow 21 $name $null))
                $result = Invoke-CallerPolicy $caller $rows -PreserveRuntime:$preserve
                Assert-Policy ($result.Rejected -and $result.Stopped.Count -eq 0 -and
                    $result.Message.Contains('21') -and $result.Message.Contains($name)) "$caller must abort before any stop for unknown $name"
            }
            $unknownExact = @((New-PolicyRow 24 'mimageviewer' $null), (New-PolicyRow 25 'mimageviewer-mcp' $null), (New-PolicyRow 26 'mimageviewer-browser-host' $null))
            $result = Invoke-CallerPolicy $caller $unknownExact -PreserveRuntime:$preserve
            Assert-Policy (-not $result.Rejected -and $result.Stopped.Count -eq 0) "$caller rejected unknown launcher/MCP/browser host"
        }
    }
    # Snapshot failure has no fallback and must precede every stop.
    $script:cimFails = $true
    foreach ($caller in @('release', 'dist', 'portable')) {
        $before = $script:cimCalls
        $result = Invoke-CallerPolicy $caller @()
        Assert-Policy ($result.Rejected -and $result.Message.Contains('mock CIM query failure') -and
            $result.Stopped.Count -eq 0 -and $script:cimCalls -eq $before + 1) "$caller CIM failure used a fallback or stopped something"
    }
    $script:cimFails = $false
    foreach ($flags in @(@{ KeepRunning = $true }, @{ SmokeTestScript = $true }, @{ DebugAssertions = $true })) {
        $before = $script:cimCalls
        $result = Invoke-CallerPolicy portable $same @flags
        Assert-Policy (-not $result.Rejected -and $result.Stopped.Count -eq 0 -and $script:cimCalls -eq $before) 'portable no-stop path queried/stopped processes'
    }
    foreach ($flags in @(@{ SmokeTestScript = $true }, @{ DebugAssertions = $true })) {
        $result = Invoke-CallerPolicy portable @((New-PolicyRow 23 'mimageviewer-core' (Join-Path $repoRoot 'target\debug\mimageviewer-core.exe'))) -PreserveRuntime @flags
        Assert-Policy ($result.Rejected -and $result.Stopped.Count -eq 0) 'diagnostic preserve-runtime guard was bypassed'
    }

    # Release retains its per-PID taskkill fallback, never touching retained rows.
    $script:policyStopFailure = 20
    $script:policyTaskkills = @()
    $result = Invoke-CallerPolicy release @($installed + (New-PolicyRow 20 'mimageviewer-core' (Join-Path $repoRoot 'target\debug\mimageviewer-core.exe')))
    Assert-Policy (-not $result.Rejected -and ($result.Stopped -join ',') -eq '20' -and
        ($script:policyTaskkills -join ',') -eq '20') 'release fallback did not stay scoped to failed target PID'
    $script:policyStopFailure = -1
    # A mocked snapshot checks .exe normalization and complete, unchanged fields.
    $script:policyProcesses = @((New-PolicyRow 27 'fixture.exe' 'C:\fixture.exe' 28))
    $before = $script:cimCalls
    $mockSnapshot = @(Get-MivProcessSnapshot)
    Assert-Policy ($script:cimCalls -eq $before + 1 -and $mockSnapshot.Count -eq 1 -and
        $mockSnapshot[0].Name -eq 'fixture' -and $mockSnapshot[0].ParentProcessId -eq 28 -and
        $mockSnapshot[0].ExecutablePath -eq 'C:\fixture.exe' -and
        $mockSnapshot[0].CreationDate -eq $script:policyProcesses[0].CreationDate) 'snapshot projection changed or queried more than once'

    # Items 2-4: ownership, exact creation times, missing timestamps, and ordering.
    $parent = New-PolicyRow 30 'mimageviewer-core' (Join-Path $runtime 'mimageviewer-core.exe')
    $child = New-PolicyRow 31 'mimageviewer-vst3-host' $bridge 30
    $orphan = New-PolicyRow 32 'mimageviewer-vst3-host' $bridge 999
    $reused = New-PolicyRow 33 'mimageviewer-susie32' $susie 34 -At ([datetime] '2026-12-03T10:00:00.1234566')
    $reusedParent = New-PolicyRow 34 'other' 'C:\other.exe'
    $liveOtherChild = New-PolicyRow 35 'mimageviewer-susie32' $susie 34
    $laterChild = New-PolicyRow 36 'mimageviewer-susie32' $susie 34 -At ([datetime] '2026-12-03T10:00:00.1234568')
    $missingChildTime = New-PolicyRow 37 'mimageviewer-vst3-host' $bridge 30 -At $null
    $missingParentTime = New-PolicyRow 38 'other' 'C:\other.exe' -At $null
    $childOfMissingTime = New-PolicyRow 39 'mimageviewer-vst3-host' $bridge 38
    $rows = @($childOfMissingTime, $missingChildTime, $laterChild, $liveOtherChild, $reused, $orphan, $child, $parent, $reusedParent, $missingParentTime)
    $selection = Select-MivBuildProcesses $rows $repoRoot -RuntimeDir $runtime -AppDataRoot $appRoot
    Assert-Policy ((Get-PolicyIds $selection.Target) -eq '30,31,32,33') 'ownership/orphan/subsecond selection failed'
    Assert-Policy ((Get-PolicyIds $selection.LeftRunning) -eq '35,36') 'equal/earlier live non-mIV parent was not retained'
    Assert-Policy ((Get-PolicyIds $selection.Undecidable) -eq '37,39') 'missing creation times must be undecidable'
    [array]::Reverse($rows)
    $reverse = Select-MivBuildProcesses $rows $repoRoot -RuntimeDir $runtime -AppDataRoot $appRoot
    foreach ($bucket in @('Target', 'Undecidable', 'LeftRunning')) {
        Assert-Policy ((Get-PolicyIds $selection.$bucket) -eq (Get-PolicyIds $reverse.$bucket)) "input ordering changed $bucket"
        foreach ($row in $selection.$bucket) { Assert-Policy ([bool] $row.Reason) 'decision is missing its reason' }
    }
    # Rule 6 inherits rules 4-5 only, not an exact-output launcher or another helper.
    $rows = @((New-PolicyRow 40 'mimageviewer' (Join-Path $repoRoot 'target\release\mimageviewer.exe')),
        (New-PolicyRow 41 'mimageviewer-vst3-host' $bridge 40),
        (New-PolicyRow 42 'mimageviewer-susie32' $susie 32), $orphan)
    $selection = Select-MivBuildProcesses $rows $repoRoot -OutputPaths @($rows[0].ExecutablePath) -AppDataRoot $appRoot
    Assert-Policy ((Get-PolicyIds $selection.Target) -eq '32,40' -and (Get-PolicyIds $selection.LeftRunning) -eq '41,42') 'helper ownership propagated beyond rules 4-5'

    # Items 6-7: path boundaries and exact names (including normalized dot segments).
    $boundaries = @(
        (New-PolicyRow 50 'mimageviewer-core' (Join-Path ($runtime + 'x') 'mimageviewer-core.exe')),
        (New-PolicyRow 51 'mimageviewer-remote' (Join-Path $runtime 'sub\mimageviewer-remote.exe')),
        (New-PolicyRow 52 'mimageviewer-core' (Join-Path $runtime 'mimageviewer-core.exe').ToUpperInvariant()),
        (New-PolicyRow 53 'mimageviewer-core' (Join-Path ($repoRoot + '-other') 'mimageviewer-core.exe')),
        (New-PolicyRow 54 'mimageviewer-71bf8e8db12abd65' (Join-Path $repoRoot 'target\debug\deps\mimageviewer-71bf8e8db12abd65.exe')),
        (New-PolicyRow 55 'mimageviewer-remote' (Join-Path $repoRoot 'target\debug\..\debug\mimageviewer-remote.exe').ToUpperInvariant()),
        (New-PolicyRow 56 'mimageviewer-vst3-host' (Join-Path ($appRoot + '-other') 'mimageviewer-vst3-host.exe')),
        (New-PolicyRow 57 'mimageviewer' (Join-Path $repoRoot 'target\other\mimageviewer.exe'))
    )
    $selection = Select-MivBuildProcesses $boundaries $repoRoot -RuntimeDir $runtime -AppDataRoot $appRoot
    Assert-Policy ((Get-PolicyIds $selection.Target) -eq '52,55' -and $selection.Undecidable.Count -eq 0) 'path/name boundary failed'
    Assert-Policy ((Get-PolicyIds $selection.LeftRunning) -eq '50,51') 'APPDATA boundary display failed'
    # Existing exact helper retains its Path-based API, including inaccessible paths.
    $inaccessible = [pscustomobject]@{}
    $inaccessible | Add-Member ScriptProperty Path { throw 'path unavailable' }
    Assert-Policy (-not (Test-MivExactBuildProcess $inaccessible @('C:\fixture.exe'))) 'legacy helper no longer handles inaccessible paths'
    Assert-Policy (Test-MivExactBuildProcess ([pscustomobject]@{ Path = 'C:\a\..\fixture.exe' }) @('C:\FIXTURE.exe')) 'legacy exact path normalization changed'

    # Item 9: retain old runtime plus same-version MCP/editor/browser-host for display.
    $displayRows = $installed + @(
        (New-PolicyRow 60 'mimageviewer-mcp' (Join-Path $runtime 'mimageviewer-mcp.exe')),
        (New-PolicyRow 61 'mimageviewer-musicvideo' (Join-Path $runtime 'mimageviewer-musicvideo.exe')),
        (New-PolicyRow 62 'mimageviewer-browser-host' (Join-Path $runtime 'mimageviewer-browser-host.exe'))
    )
    $result = Invoke-CallerPolicy release $displayRows
    Assert-Policy ((Get-PolicyIds $result.Selection.LeftRunning) -eq '1,2,3,4,5,60,61,62') 'left-running display membership wrong'
    $display = @($releaseAst.EndBlock.Statements | Where-Object {
        $_ -is [Management.Automation.Language.IfStatementAst] -and $_.Clauses[0].Item1.Extent.Text -eq '$processSelection.LeftRunning.Count -gt 0'
    })
    Assert-Policy ($display.Count -eq 1 -and $display[0].Extent.StartOffset -gt $releaseAst.Extent.Text.LastIndexOf('removed stale extracted')) 'left-running display is not at end of release script'
    & {
        $processSelection = $result.Selection
        $script:displayLines = @()
        function Write-Host { $script:displayLines += ($args -join ' ') }
        Invoke-Expression $display[0].Extent.Text
        foreach ($row in $displayRows) {
            Assert-Policy ([bool] ($script:displayLines | Where-Object { $_ -eq ('  {0} {1} {2}' -f $row.ProcessId, $row.Name, $row.ExecutablePath) })) 'display omitted PID/name/path'
        }
        Assert-Policy (($script:displayLines -join ' ').Contains('Close them before launching target\release\mimageviewer.exe, or the running instance is activated.')) 'activation warning missing'
    }

    # Item 10: each caller builds its own real context. Every exact output has a
    # fixture; deleting any one dist output must invalidate union equality.
    $contexts = @{}
    foreach ($caller in @('release', 'portable', 'dist')) { $contexts[$caller] = Invoke-CallerPolicy $caller @() }
    $allOutputs = @($contexts.dist.Outputs + $contexts.release.Outputs + $contexts.portable.Outputs | Sort-Object -Unique)
    $unionRows = @($displayRows) + @($parent, $child, $orphan) + $boundaries
    $nextId = 100
    foreach ($output in $allOutputs) {
        $unionRows += New-PolicyRow $nextId ([IO.Path]::GetFileNameWithoutExtension($output)) $output
        $nextId++
    }
    foreach ($flags in @(@{}, @{ PreserveRuntime = $true }, @{ SkipRustTests = $true })) {
        $releaseResult = Invoke-CallerPolicy release $unionRows @flags
        $portableResult = Invoke-CallerPolicy portable $unionRows @flags
        $distResult = Invoke-CallerPolicy dist $unionRows @flags
        $unionIds = Get-PolicyIds @($releaseResult.Selection.Target + $portableResult.Selection.Target)
        Assert-Policy ((Get-PolicyIds $distResult.Selection.Target) -eq $unionIds) 'dist start set differs from release/portable union'
        Assert-Policy ($distResult.Runtime -eq $releaseResult.Runtime -and $distResult.AppData -eq $releaseResult.AppData -and
            -not $portableResult.Runtime -and -not $portableResult.AppData) 'caller runtime/APPDATA contexts changed'
        foreach ($dropped in $distResult.Outputs) {
            $reduced = @($distResult.Outputs | Where-Object { $_ -ne $dropped })
            $mutant = Select-MivBuildProcesses $unionRows $repoRoot -OutputPaths $reduced -RuntimeDir $distResult.Runtime -AppDataRoot $distResult.AppData
            Assert-Policy ((Get-PolicyIds $mutant.Target) -ne $unionIds) "missing dist output escaped union test: $dropped"
        }
    }

    # Item 12: evaluate the shell's actual PowerShell query with mocked CIM.
    $queryStart = $shell.IndexOf('    $ErrorActionPreference = "Stop"')
    $queryEnd = $shell.IndexOf("`n')", $queryStart)
    Assert-Policy ($queryStart -ge 0 -and $queryEnd -gt $queryStart) 'shell query boundary missing'
    $shellQuery = $shell.Substring($queryStart, $queryEnd - $queryStart)
    $script:policyProcesses = $unionRows
    Push-Location $repoRoot
    try { $queryResult = @(Invoke-Expression $shellQuery) } finally { Pop-Location }
    Assert-Policy (($queryResult -join ',') -eq (Get-PolicyIds $releaseResult.Selection.Target)) 'shell/release target sets differ'
    Assert-Policy ($shell -notmatch 'taskkill\s+//IM') 'shell still stops by name'
    foreach ($rows in @(@((New-PolicyRow 70 'mimageviewer-core' $null)), $unionRows)) {
        $script:policyProcesses = $rows
        $script:cimFails = ($rows.Count -gt 1)
        $rejected = $false
        try { Invoke-Expression $shellQuery | Out-Null } catch { $rejected = $true }
        Assert-Policy $rejected 'shell query did not fail on undecidable/CIM failure'
    }
    $script:cimFails = $false

    # Run only the shell preflight/process block with command stubs. This
    # verifies refusal happens before its first mocked process query/stop/build.
    if (-not $PowerShellOnly) {
    $bash = Join-Path $env:ProgramFiles 'Git\bin\bash.exe'
    Assert-Policy (Test-Path -LiteralPath $bash -PathType Leaf) 'Git Bash missing for shell policy regression'
    $oldPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { $bashVersion = @(& $bash --version 2>&1); $bashExit = $LASTEXITCODE }
    finally { $ErrorActionPreference = $oldPreference }
    Assert-Policy ($bashExit -eq 0) "Git Bash could not start (exit $bashExit): $($bashVersion -join ' ')"
    & $bash -n (Join-Path $PSScriptRoot 'build-release.sh')
    Assert-Policy ($LASTEXITCODE -eq 0) 'build-release.sh Bash syntax check failed'
    $blockEnd = $shell.IndexOf('# T56 (Codex R-REL-002)')
    Assert-Policy ($blockEnd -gt $queryEnd) 'shell policy boundary missing'
    $mockShell = @'
function powershell.exe { printf 'query\n' >> "$MIV_POLICY_LOG"; if [[ "$*" == *'Select-MivBuildProcesses'* ]]; then [[ "${MIV_POLICY_QUERY_FAIL:-0}" == 1 ]] && return 37; printf '10\n12\n'; fi; }
function taskkill { printf 'stop:%s\n' "$*" >> "$MIV_POLICY_LOG"; return 0; }
function sleep { :; }
function cargo { printf 'build:%s\n' "$*" >> "$MIV_POLICY_LOG"; }
'@
    $shellPath = Join-Path $testRoot 'shell-policy.sh'
    $shellText = $mockShell + "`n" + $shell.Substring(0, $blockEnd) + "`ncargo `"`$@`"`n"
    [IO.File]::WriteAllText($shellPath, $shellText.Replace("`r`n", "`n"), (New-Object Text.UTF8Encoding($false)))
    $env:MIV_POLICY_LOG = Join-Path $testRoot 'shell.log'
    foreach ($option in @('--target-dir', '--target', '--profile', '--out-dir', '--artifact-dir', '--config', '--message-format', '--unknown')) {
        foreach ($arguments in @(@($option, 'unexpected-output'), @($option + '=unexpected-output'))) {
            $oldPreference = $ErrorActionPreference
            $ErrorActionPreference = 'Continue'
            try { & $bash $shellPath.Replace('\', '/') @arguments 2>$null | Out-Null; $shellExit = $LASTEXITCODE }
            finally { $ErrorActionPreference = $oldPreference }
            Assert-Policy ($shellExit -ne 0 -and -not (Test-Path $env:MIV_POLICY_LOG)) "shell override reached query/stop/build: $arguments"
        }
    }
    foreach ($arguments in @(@('--features'), @('-j'), @('--jobs=2'), @('-j2'), @('--jobs', '--config'))) {
        $oldPreference = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try { & $bash $shellPath.Replace('\', '/') @arguments 2>$null | Out-Null; $shellExit = $LASTEXITCODE }
        finally { $ErrorActionPreference = $oldPreference }
        Assert-Policy ($shellExit -ne 0 -and -not (Test-Path $env:MIV_POLICY_LOG)) "shell invalid form reached query/stop/build: $arguments"
    }
    & $bash $shellPath.Replace('\', '/') --features example | Out-Null
    Assert-Policy ($LASTEXITCODE -eq 0) 'shell rejected ordinary Cargo arguments'
    $shellLog = Get-Content -LiteralPath $env:MIV_POLICY_LOG -Raw
    Assert-Policy ($shellLog.Contains('query') -and $shellLog.Contains('stop://PID 10 //F') -and $shellLog.Contains('stop://PID 12 //F') -and @($shellLog -split "`n" | Where-Object { $_ -like 'stop:*' }).Count -eq 2 -and $shellLog.Contains('build:--features example')) 'shell command stubs did not exercise valid path'
    Remove-Item -LiteralPath $env:MIV_POLICY_LOG
    $env:MIV_POLICY_QUERY_FAIL = '1'
    $oldPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { & $bash $shellPath.Replace('\', '/') 2>$null | Out-Null; $shellExit = $LASTEXITCODE }
    finally { $ErrorActionPreference = $oldPreference; Remove-Item Env:MIV_POLICY_QUERY_FAIL }
    $failedLog = Get-Content -LiteralPath $env:MIV_POLICY_LOG -Raw
    Assert-Policy ($shellExit -ne 0 -and $failedLog -notmatch 'stop:|build:') 'failed shell query reached taskkill/build'
    foreach ($arguments in @(
        @('--features=example'), @('--all-features'), @('--no-default-features'), @('--locked'),
        @('--frozen'), @('--offline'), @('-v'), @('--verbose'), @('-j', '2'), @('--jobs', '2')
    )) {
        & $bash $shellPath.Replace('\', '/') @arguments | Out-Null
        Assert-Policy ($LASTEXITCODE -eq 0) "shell rejected allowed form: $arguments"
    }

    $artifactFunctionStart = $shell.IndexOf('invoke_release_cargo()')
    $artifactFunctionEnd = $shell.IndexOf('# An installed launcher', $artifactFunctionStart)
    Assert-Policy ($artifactFunctionStart -ge 0 -and $artifactFunctionEnd -gt $artifactFunctionStart) 'shell artifact wrapper missing'
    $artifactShell = Join-Path $testRoot 'shell-artifact.sh'
    $artifactShellText = "set -euo pipefail`nfunction cargo { cat `"`$MIV_CARGO_ARTIFACT_JSON`"; }`n" +
        $shell.Substring($artifactFunctionStart, $artifactFunctionEnd - $artifactFunctionStart) +
        "`ninvoke_release_cargo mimageviewer-mcp.exe build --release -p mimageviewer-mcp --bin mimageviewer-mcp`n" +
        "printf 'after-artifact' > `"`$MIV_POLICY_LOG`"`n"
    [IO.File]::WriteAllText($artifactShell, $artifactShellText.Replace("`r`n", "`n"), (New-Object Text.UTF8Encoding($false)))
    $env:MIV_CARGO_ARTIFACT_JSON = Join-Path $testRoot 'artifact.json'
    New-Item -ItemType Directory -Path (Join-Path $unicodeRoot 'scripts') -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'check-cargo-build-output.py') -Destination (Join-Path $unicodeRoot 'scripts\check-cargo-build-output.py')
    Push-Location $unicodeRoot
    try {
        foreach ($fresh in @($true, $false)) {
            foreach ($correctPath in @($true, $false)) {
                Remove-Item -LiteralPath $env:MIV_POLICY_LOG -ErrorAction SilentlyContinue
                $artifactPath = if ($correctPath) { $unicodeExecutable } else { Join-Path $testRoot 'mimageviewer-mcp.exe' }
                $artifactJson = @{ reason = 'compiler-artifact'; executable = $artifactPath; fresh = $fresh } | ConvertTo-Json -Compress
                [IO.File]::WriteAllText($env:MIV_CARGO_ARTIFACT_JSON, $artifactJson + "`n", (New-Object Text.UTF8Encoding($false)))
                $oldPreference = $ErrorActionPreference
                $ErrorActionPreference = 'Continue'
                try { & $bash $artifactShell.Replace('\', '/') 2>$null | Out-Null; $shellExit = $LASTEXITCODE }
                finally { $ErrorActionPreference = $oldPreference }
                Assert-Policy (($shellExit -eq 0) -eq $correctPath) "shell artifact result wrong: correct=$correctPath fresh=$fresh"
                Assert-Policy ((Test-Path $env:MIV_POLICY_LOG) -eq $correctPath) 'shell artifact mismatch reached next stage'
            }
        }
    } finally { Pop-Location }
    }

    # MCP participates in the same diagnostic manifest hash contract as the
    # existing companions; importing these functions never runs a product build.
    foreach ($functionName in @('Write-SmokeBuildManifest', 'Assert-SmokeBuildManifest')) {
        $definition = @($portableAst.FindAll({
            param($node)
            $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $functionName
        }, $true))
        Assert-Policy ($definition.Count -eq 1) "manifest function missing: $functionName"
        Invoke-Expression $definition[0].Extent.Text
    }
    $fixturePaths = @('core', 'remote', 'epub', 'mcp', 'editor', 'browser-host') | ForEach-Object {
        $fixture = Join-Path $testRoot ($_.ToString() + '.exe')
        Set-Content -LiteralPath $fixture -Value $_ -Encoding ASCII
        $fixture
    }
    $manifestPath = Join-Path $testRoot 'manifest.json'
    Write-SmokeBuildManifest $manifestPath 'fixture-source' @fixturePaths
    Assert-SmokeBuildManifest $manifestPath 'fixture-source' @fixturePaths
    Set-Content -LiteralPath $fixturePaths[3] -Value 'changed-mcp' -Encoding ASCII
    $rejected = $false
    try { Assert-SmokeBuildManifest $manifestPath 'fixture-source' @fixturePaths }
    catch { $rejected = $_.Exception.Message.Contains('hash does not match') }
    Assert-Policy $rejected 'changed MCP was accepted by portable manifest'
    $consumer = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'ui-smoke\release-checks\Support.ps1') -Raw -Encoding UTF8
    Assert-Policy ($consumer.Contains("(Join-Path `$smoke 'mimageviewer-mcp.exe')")) 'release checks omitted MCP manifest hash'
    Assert-Policy ($consumer.Contains("(Join-Path `$smoke 'mimageviewer-browser-host.exe')")) 'browser818_bundle: release checks omitted host manifest hash'
    Write-Host '[build-process-policy-test] mocked process/caller checks PASS'
    Remove-Item Function:Get-CimInstance
    # Item 11: one real snapshot, without creating a child process.
    $realSnapshot = @(Get-MivProcessSnapshot)
    $self = @($realSnapshot | Where-Object { $_.ProcessId -eq $PID })
    Assert-Policy ($self.Count -eq 1) 'snapshot omitted this test process'
    Assert-Policy ($self[0].ParentProcessId -gt 0 -and $null -ne $self[0].CreationDate -and
        $self[0].ExecutablePath -and $self[0].Name -notlike '*.exe') 'snapshot fields are missing'

} finally {
    foreach ($name in $environmentNames) { [Environment]::SetEnvironmentVariable($name, $savedEnvironment[$name], 'Process') }
    $cleanup = [IO.Path]::GetFullPath($testRoot).TrimEnd('\')
    Assert-Policy ($cleanup.StartsWith($tempRoot + '\', [StringComparison]::OrdinalIgnoreCase)) 'cleanup escaped temp'
    if (Test-Path -LiteralPath $cleanup) { Remove-Item -LiteralPath $cleanup -Recurse -Force }
}
if ($PowerShellOnly) { Write-Host '[build-process-policy-test] PowerShell-only PASS; Bash execution was explicitly excluded' }
else { Write-Host '[build-process-policy-test] PASS' }
