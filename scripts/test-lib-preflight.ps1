# Mocked test-lib-full flow regressions. No Git, Cargo or application is started.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'test-tools-common.ps1')
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$fixture = Join-Path $repo ('target/test-lib-preflight-' + [guid]::NewGuid().ToString('N'))
$scripts = Join-Path $fixture 'scripts'
[void] [IO.Directory]::CreateDirectory($scripts)
$utf8 = New-Object Text.UTF8Encoding($false)
$log = Join-Path $fixture 'calls.log'
$store = Join-Path $fixture 'target/test-lib-full'
function Assert-That([bool] $Condition, [string] $Message) {
    if (-not $Condition) { throw "[test-lib-preflight] $Message" }
}
function Fixture-Text([string] $Path, [string] $Text) {
    [IO.File]::WriteAllText($Path, $Text, $utf8)
}
# Execute the real wrapper unchanged, with only its external dependencies mocked.
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'test-lib-full.ps1') -Destination $scripts
Fixture-Text (Join-Path $scripts 'setup-test-dlls.ps1') '# No DLL staging in this fixture.'
$common = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'test-tools-common.ps1'))
$common += @'

$script:mockRoot = Split-Path -Parent $PSScriptRoot
$script:mockSettings = ConvertFrom-Json ([IO.File]::ReadAllText((Join-Path $script:mockRoot 'settings.json')))
function Write-MockCall([string] $Text) {
    [IO.File]::AppendAllText((Join-Path $script:mockRoot 'calls.log'), $Text + "`n")
}
function Invoke-MivTool { throw 'Unexpected real tool invocation in preflight fixture' }
function Invoke-MivViewerContextAudit { return 0 }
function Get-MivSourceId {
    if ($script:mockSettings.SourceFailure) { throw 'mock source unavailable' }
    return 'mock-source'
}
function Get-MivEnvironmentId { return 'mock-environment' }
function Get-MivNativeRuntimeId { return 'mock-runtime' }
function cargo {
    $command = @($args)
    Write-MockCall ($command -join ' ')
    if ($command[0] -eq 'check') {
        Write-Host 'mock check stdout'
        [Console]::Error.WriteLine('mock check stderr: src/non_test.rs:17')
        if ($script:mockSettings.CheckThrows) { throw 'mock Cargo launch failure' }
        $global:LASTEXITCODE = [int] $script:mockSettings.CheckExit
    } elseif ($command[0] -eq 'nextest') {
        $global:LASTEXITCODE = [int] $script:mockSettings.NextestExit
    } else { throw 'Unexpected mock Cargo command' }
}
$script:realNewRun = ${function:New-MivTestRun}
function New-MivTestRun {
    param([string] $RepoRoot, [string] $StoreName, [string] $NextestProfile)
    Write-MockCall 'prepare-ledger'
    if ($script:mockSettings.LedgerFailure) { throw 'mock ledger unavailable' }
    return & $script:realNewRun @PSBoundParameters
}
function Invoke-MivNextest {
    param([string] $RepoRoot, [string[]] $Selection, [string[]] $FeatureArguments,
        [string] $CargoProfile, [string] $NextestProfile, $Run)
    $command = @('nextest', 'run') + $Selection + $FeatureArguments
    & cargo @command
    $code = $LASTEXITCODE
    [IO.File]::WriteAllText($Run.JUnit, '<testsuites tests="1" skipped="0" failures="0" errors="0" time="0.1"><testsuite><testcase name="ok"/></testsuite></testsuites>')
    return [pscustomobject]@{ ExitCode = $code; Command = @('cargo') + $command; WallSeconds = 0.1 }
}
'@
Fixture-Text (Join-Path $scripts 'test-tools-common.ps1') $common
function Run-Wrapper {
    param([hashtable] $Settings = @{}, [string[]] $Arguments = @(), [switch] $ChildScope)
    $values = @{ CheckExit = 0; NextestExit = 0; SourceFailure = $false; LedgerFailure = $false; CheckThrows = $false }
    foreach ($key in $Settings.Keys) { $values[$key] = $Settings[$key] }
    Fixture-Text (Join-Path $fixture 'settings.json') ($values | ConvertTo-Json)
    Fixture-Text $log ''
    $childArgs = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File',
        (Join-Path $scripts 'test-lib-full.ps1'), '-RepoRoot', $fixture, '-MinimumTests', '1') + $Arguments
    if ($ChildScope) {
        # Like run-heavy's -Command invocation: the wrapper has a child script
        # scope instead of being the process's top-level -File script. Force
        # ensures these probes actually check, even after an earlier success.
        $wrapperQuoted = (Join-Path $scripts 'test-lib-full.ps1').Replace("'", "''")
        $fixtureQuoted = $fixture.Replace("'", "''")
        $command = "& '$wrapperQuoted' -RepoRoot '$fixtureQuoted' -MinimumTests 1 -Force; exit `$global:LASTEXITCODE"
        $childArgs = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-Command', $command)
    }
    return Invoke-MivTool 'powershell.exe' $childArgs $fixture
}
function Read-Calls { return @([IO.File]::ReadAllLines($log)) }
function Receipt-Count { return @(Get-ChildItem -LiteralPath $store -Filter '*.json' -File -ErrorAction SilentlyContinue).Count }
try {
    # Even a structurally valid old success must MISS, then run check before tests.
    [void] [IO.Directory]::CreateDirectory($store)
    $oldJUnit = Join-Path $fixture 'old-junit.xml'
    Fixture-Text $oldJUnit '<testsuites tests="1" skipped="0" failures="0" errors="0" time="0.1"><testsuite><testcase name="ok"/></testsuite></testsuites>'
    $oldCommand = @('nextest-run-v1', '-p', 'mimageviewer', '--lib', '-E', 'all()', 'test', 'default',
        'ignore-default-filter', 'run-ignored=default', 'retries=0', 'fail-fast=false')
    $oldKey = Get-MivTextHash (($oldCommand -join "`n") + "`nmock-source`nmock-environment`nmock-runtime")
    $oldReceipt = @{ schema = 1; key = $oldKey; source = 'mock-source'; exit_code = 0; executed = 1; passed = 1; failed = 0
        skipped = 0; test_seconds = 0.1; completed_utc = 'old-success'; command = @('cargo', 'nextest', 'run')
        junit = $oldJUnit; run_directory = $fixture }
    Fixture-Text (Join-Path $store ($oldKey + '.json')) ($oldReceipt | ConvertTo-Json)
    $run = Run-Wrapper
    $calls = @(Read-Calls)
    Assert-That ($run.ExitCode -eq 0 -and $run.StdOut.Contains('MISS') -and -not $run.StdOut.Contains('HIT:')) "old receipt reused: $($run.StdOut) $($run.StdErr)"
    Assert-That ($calls.Count -eq 3 -and $calls[0] -eq 'check -p mimageviewer --lib --bins' -and $calls[1] -eq 'prepare-ledger' -and $calls[2].StartsWith('nextest run ')) 'check did not run once before ledger/nextest'
    Assert-That ($run.StdOut.Contains('mock check stdout') -and $run.StdErr.Contains('src/non_test.rs:17') -and $run.StdOut -match '\[test-lib-full\] non-test check: \d+\.\ds') 'check diagnostics or elapsed time hidden'
    Assert-That ((Receipt-Count) -eq 2) 'new success receipt missing'
    Write-Host '[test-lib-preflight] old receipt MISS; check then nextest; output/time; new receipt PASS'

    $hit = Run-Wrapper -Settings @{ CheckExit = 37 }
    Assert-That ($hit.ExitCode -eq 0 -and $hit.StdOut.Contains('HIT:') -and @(Read-Calls).Count -eq 0) 'verified new receipt did not skip check and nextest'
    Write-Host '[test-lib-preflight] new receipt HIT skips both commands PASS'

    $failure = Run-Wrapper -Settings @{ CheckExit = 37 } -Arguments @('-Force')
    Assert-That ($failure.ExitCode -eq 6 -and @(Read-Calls).Count -eq 1 -and $failure.StdOut.Contains('non-test build did not pass') -and $failure.StdOut.Contains('fix it and rerun')) 'check failure started tests or returned wrong code/diagnostic'
    Assert-That ((Receipt-Count) -eq 1) 'failed forced check left a newer success reusable'
    $retry = Run-Wrapper
    Assert-That ($retry.ExitCode -eq 0 -and $retry.StdOut.Contains('MISS') -and @(Read-Calls).Count -eq 3) 'failed forced check did not invalidate prior success'
    Write-Host '[test-lib-preflight] check failure exits 6 without nextest/receipt; Force invalidation PASS'

    $before = Receipt-Count
    $featureRun = Run-Wrapper -Arguments @('-Features', 'extra,test-script', '-NoDefaultFeatures')
    $calls = @(Read-Calls)
    Assert-That ($featureRun.ExitCode -eq 0 -and $calls.Count -eq 3 -and $calls[0] -eq 'check -p mimageviewer --lib --bins --features extra,test-script --no-default-features' -and $calls[2].Contains('--features extra,test-script --no-default-features')) 'features not shared by check/nextest'
    $featureHit = Run-Wrapper -Arguments @('-Features', 'extra,test-script', '-NoDefaultFeatures')
    Assert-That ($featureHit.ExitCode -eq 0 -and $featureHit.StdOut.Contains('HIT:') -and @(Read-Calls).Count -eq 0 -and (Receipt-Count) -eq ($before + 1)) 'feature-specific success was not reusable'
    Write-Host '[test-lib-preflight] Features/NoDefaultFeatures forwarding and separate HIT PASS'

    $before = Receipt-Count
    $fallback = Run-Wrapper -Settings @{ LedgerFailure = $true } -Arguments @('-Features', 'fallback')
    $calls = @(Read-Calls)
    Assert-That ($fallback.ExitCode -eq 0 -and $calls.Count -eq 3 -and $calls[0] -eq 'check -p mimageviewer --lib --bins --features fallback' -and $calls[1] -eq 'prepare-ledger' -and $calls[2].StartsWith('nextest run ') -and $fallback.StdOut.Contains('without a ledger')) 'no-ledger fallback skipped check or nextest'
    Assert-That ((Receipt-Count) -eq $before) 'fallback wrote a success receipt'
    $fallbackFailure = Run-Wrapper -Settings @{ LedgerFailure = $true; CheckExit = 37 } -Arguments @('-Features', 'fallback')
    Assert-That ($fallbackFailure.ExitCode -eq 6 -and @(Read-Calls).Count -eq 1 -and (Receipt-Count) -eq $before) 'check failure reached no-ledger fallback'
    $fallbackNextestFailure = Run-Wrapper -Settings @{ LedgerFailure = $true; NextestExit = 100 } -Arguments @('-Features', 'fallback')
    Assert-That ($fallbackNextestFailure.ExitCode -eq 100 -and @(Read-Calls).Count -eq 3) 'fallback hid nextest failure'
    Write-Host '[test-lib-preflight] ledger failure fallback checks first and preserves nextest exit PASS'

    $unkeyed = Run-Wrapper -Settings @{ SourceFailure = $true; CheckExit = 37 }
    Assert-That ($unkeyed.ExitCode -eq 6 -and @(Read-Calls).Count -eq 1 -and (Receipt-Count) -eq $before) 'unavailable source identity bypassed failing check'
    $launchFailure = Run-Wrapper -Settings @{ CheckThrows = $true } -Arguments @('-Features', 'launch-error')
    Assert-That ($launchFailure.ExitCode -eq 6 -and @(Read-Calls).Count -eq 1 -and $launchFailure.StdOut.Contains('mock Cargo launch failure')) 'launch failure was accepted'
    $nextestFailure = Run-Wrapper -Settings @{ NextestExit = 100 } -Arguments @('-Features', 'nextest-error')
    Assert-That ($nextestFailure.ExitCode -eq 100 -and (Receipt-Count) -eq $before) 'nextest failure code or receipt behavior changed'
    Write-Host '[test-lib-preflight] no source key, launch failure and nextest failure PASS'

    $scopedSuccess = Run-Wrapper -ChildScope
    $calls = @(Read-Calls)
    Assert-That ($scopedSuccess.ExitCode -eq 0 -and $calls.Count -eq 3 -and $calls[0] -eq 'check -p mimageviewer --lib --bins' -and $calls[2].StartsWith('nextest run ')) "child-scope check success did not reach nextest: $($scopedSuccess.StdOut) $($scopedSuccess.StdErr)"
    $scopedFailure = Run-Wrapper -ChildScope -Settings @{ CheckExit = 37 }
    Assert-That ($scopedFailure.ExitCode -eq 6 -and @(Read-Calls).Count -eq 1) 'child-scope check failure did not stop before nextest with exit 6'
    $scopedFallback = Run-Wrapper -ChildScope -Settings @{ LedgerFailure = $true; NextestExit = 100 }
    Assert-That ($scopedFallback.ExitCode -eq 100 -and @(Read-Calls).Count -eq 3) 'child-scope fallback hid nextest exit code'
    Write-Host '[test-lib-preflight] -Command child-scope success, check failure and fallback exit PASS'
    Write-Host "[test-lib-preflight] PASS; fixture/logs: $fixture"
} catch {
    Write-Host "[test-lib-preflight] FAIL: $_"
    Write-Host "[test-lib-preflight] fixture/logs: $fixture"
    exit 1
}
exit 0
