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
$argumentLog = Join-Path $fixture 'arguments.jsonl'
$store = Join-Path $fixture 'target/test-lib-full'
function Assert-That([bool] $Condition, [string] $Message) {
    if (-not $Condition) { throw "[test-lib-preflight] $Message" }
}
function Fixture-Text([string] $Path, [string] $Text) {
    [IO.File]::WriteAllText($Path, $Text, $utf8)
}
# Execute the real wrapper unchanged, with only its external dependencies mocked.
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'test-lib-full.ps1') -Destination $scripts
$listPath = Join-Path $fixture '.config/nextest-release-only.txt'
[void] [IO.Directory]::CreateDirectory((Split-Path -Parent $listPath))
$productionList = [IO.File]::ReadAllText((Join-Path $repo '.config/nextest-release-only.txt'))
# Keep the exact-name legacy probes independent of the production module list.
$validList = ($productionList -split '\r?\n' | Where-Object { -not $_.Trim().EndsWith('::*', [StringComparison]::Ordinal) }) -join "`n"
Fixture-Text $listPath $validList
$names = @($validList -split '\r?\n' | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') })
$onlyExpression = ($names | ForEach-Object { "test(=$_)" }) -join ' | '
$excludeExpression = "all() - ($onlyExpression)"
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
    # Keep the readable order log, plus a lossless record of each argument.
    $record = @{ Arguments = $command } | ConvertTo-Json -Compress
    [IO.File]::AppendAllText((Join-Path $script:mockRoot 'arguments.jsonl'), $record + "`n")
    if ($command[0] -eq 'check') {
        Write-Host 'mock check stdout'
        [Console]::Error.WriteLine('mock check stderr: src/non_test.rs:17')
        if ($script:mockSettings.CheckThrows) { throw 'mock Cargo launch failure' }
        $global:LASTEXITCODE = [int] $script:mockSettings.CheckExit
    } elseif ($command[0] -eq 'nextest' -and $command[1] -eq 'list') {
        $index = 0
        $listNames = @($script:mockSettings.ListNames)
        if ($listNames.Count -eq 0) { $listNames = [IO.File]::ReadAllLines((Join-Path $script:mockRoot '.config/nextest-release-only.txt')) }
        foreach ($line in $listNames) {
            $name = $line.Trim()
            if ($name -and -not $name.StartsWith('#') -and $script:mockSettings.MissingNames -notcontains $name) {
                # Include plain, ANSI, trailing metadata and both together.
                $display = if ($index -eq 0 -or $index -eq 2) { "$([char]27)[1;32m$name$([char]27)[0m" } else { $name }
                $suffix = if ($index -eq 1 -or $index -eq 2) { ' [bin: fixture] [cwd: fixture] [build platform: host]' } else { '' }
                if ($script:mockSettings.SkippedNames -contains $name) { $suffix += " (skipped)`t " }
                "mimageviewer   $display$suffix"
                $index++
            }
        }
        if ($script:mockSettings.ListThrows) { throw 'mock list launch failure' }
        $global:LASTEXITCODE = [int] $script:mockSettings.ListExit
    } elseif ($command[0] -eq 'nextest' -and $command[1] -eq 'run') {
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
    param([hashtable] $Settings = @{}, [string[]] $Arguments = @(), [switch] $ChildScope,
        [string] $ListExpression = $onlyExpression)
    $values = @{ CheckExit = 0; NextestExit = 0; SourceFailure = $false; LedgerFailure = $false; CheckThrows = $false
        MissingNames = @(); SkippedNames = @(); ListNames = @(); ListExit = 0; ListThrows = $false }
    foreach ($key in $Settings.Keys) { $values[$key] = $Settings[$key] }
    Fixture-Text (Join-Path $fixture 'settings.json') ($values | ConvertTo-Json)
    Fixture-Text $log ''
    Fixture-Text $argumentLog ''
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
    $result = Invoke-MivTool 'powershell.exe' $childArgs $fixture
    foreach ($call in (Read-ArgumentCalls)) {
        $command = @($call.Arguments)
        if ($command[0] -eq 'nextest') {
            $expected = if ($command[1] -eq 'list') { $ListExpression }
                elseif ($Arguments -contains '-ExcludeReleaseOnly') { "all() - ($ListExpression)" } else { 'all()' }
            Assert-FilterArgument $command $expected
        }
    }
    return $result
}
function Read-Calls { return @([IO.File]::ReadAllLines($log)) }
function Read-ArgumentCalls {
    return @([IO.File]::ReadAllLines($argumentLog) | ForEach-Object { ConvertFrom-Json $_ })
}
function Assert-FilterArgument([string[]] $Command, [string] $Expected) {
    $positions = @(for ($i = 0; $i -lt $Command.Count; $i++) { if ($Command[$i] -eq '-E') { $i } })
    Assert-That ($positions.Count -eq 1 -and $positions[0] + 1 -lt $Command.Count -and $Command[$positions[0] + 1] -ceq $Expected) '-E must be followed by exactly one argument containing the complete expression'
}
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
    Assert-That ($calls[2] -eq 'nextest run -p mimageviewer --lib -E all()') 'default selection changed or list was called'
    $defaultCommand = @('nextest-run-v2-with-non-test-check', 'check', '-p', 'mimageviewer', '--lib', '--bins',
        'then-nextest', '-p', 'mimageviewer', '--lib', '-E', 'all()', 'test', 'default',
        'ignore-default-filter', 'run-ignored=default', 'retries=0', 'fail-fast=false')
    $defaultKey = Get-MivTextHash (($defaultCommand -join "`n") + "`nmock-source`nmock-environment`nmock-runtime")
    Assert-That ([IO.File]::Exists((Join-Path $store ($defaultKey + '.json')))) 'default receipt key changed'
    $defaultReceipt = ConvertFrom-Json ([IO.File]::ReadAllText((Join-Path $store ($defaultKey + '.json'))))
    Assert-That (-not $defaultReceipt.PSObject.Properties['excluded_release_only']) 'default receipt shape changed'
    $passLines = @($run.StdOut -split '\r?\n' | Where-Object { $_.StartsWith('[test-lib-full] PASS:') })
    Assert-That ($passLines.Count -eq 1 -and $passLines[0] -ceq '[test-lib-full] PASS: 1 passed, 0 skipped; 0.1s') 'default PASS line changed'
    Assert-That ($run.StdOut.Contains('mock check stdout') -and $run.StdErr.Contains('src/non_test.rs:17') -and $run.StdOut -match '\[test-lib-full\] non-test check: \d+\.\ds') 'check diagnostics or elapsed time hidden'
    Assert-That ((Receipt-Count) -eq 2) 'new success receipt missing'
    Write-Host '[test-lib-preflight] old receipt MISS; check then nextest; output/time; new receipt PASS'

    $hit = Run-Wrapper -Settings @{ CheckExit = 37 }
    Assert-That ($hit.ExitCode -eq 0 -and $hit.StdOut.Contains('HIT:') -and @(Read-Calls).Count -eq 0) 'verified new receipt did not skip check and nextest'
    $hitLines = @($hit.StdOut -split '\r?\n' | Where-Object { $_.StartsWith('[test-lib-full] HIT:') })
    Assert-That ($hitLines.Count -eq 1 -and $hitLines[0] -ceq "[test-lib-full] HIT: 1 passed, 0 skipped; 0.1s; $($defaultReceipt.completed_utc)") 'default HIT line changed'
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
    Assert-That (-not $fallback.StdOut.Contains('[test-lib-full] PASS:')) 'default fallback added a PASS line'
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

    # Separate feature identities let each direction start with only one receipt.
    foreach ($excludeFirst in @($true, $false)) {
        $feature = if ($excludeFirst) { 'exclude-first' } else { 'default-first' }
        foreach ($exclude in @($excludeFirst, (-not $excludeFirst))) {
            $arguments = @('-Features', $feature)
            if ($exclude) { $arguments += '-ExcludeReleaseOnly' }
            $probe = Run-Wrapper -Arguments $arguments
            $calls = @(Read-Calls)
            Assert-That ($probe.ExitCode -eq 0 -and $probe.StdOut.Contains('MISS')) 'opposite selection reused success'
            if ($exclude) {
                Assert-That ($calls.Count -eq 4 -and $calls[0].StartsWith('check ') -and $calls[1] -eq "nextest list -p mimageviewer --lib --features $feature --cargo-profile test --profile default --color never --ignore-default-filter --run-ignored default -E $onlyExpression --message-format oneline" -and $calls[2] -eq 'prepare-ledger' -and $calls[3] -eq "nextest run -p mimageviewer --lib -E $excludeExpression --features $feature") 'exclusion expression, arguments or check/list/run order changed'
                $probeLines = @($probe.StdOut -split '\r?\n')
                $startLine = "[test-lib-full] excluding $($names.Count) release-only tests (.config/nextest-release-only.txt)"
                Assert-That ($probeLines[0] -ceq $startLine -and @($probeLines | Where-Object { $_ -ceq $startLine }).Count -eq 1) 'standalone starting exclusion line missing'
                Assert-That ($probe.StdOut -match 'PASS:.*excluding') 'exclusion PASS display missing'
                $markedCommand = @('nextest-run-v2-with-non-test-check', 'check', '-p', 'mimageviewer', '--lib', '--bins',
                    '--features', $feature, 'then-nextest', '-p', 'mimageviewer', '--lib', '-E', $excludeExpression,
                    '--features', $feature, 'test', 'default', 'ignore-default-filter', 'run-ignored=default',
                    'retries=0', 'fail-fast=false', 'exclude-release-only')
                $markedKey = Get-MivTextHash (($markedCommand -join "`n") + "`nmock-source`nmock-environment`nmock-runtime")
                Assert-That ([IO.File]::Exists((Join-Path $store ($markedKey + '.json')))) 'explicit exclusion command identity marker missing'
            } else {
                Assert-That ($calls.Count -eq 3 -and $calls[2] -eq "nextest run -p mimageviewer --lib -E all() --features $feature") 'default selection no longer all()'
            }
            $hit = Run-Wrapper -Arguments $arguments -Settings @{ ListExit = 37 }
            Assert-That ($hit.ExitCode -eq 0 -and $hit.StdOut.Contains('HIT:') -and @(Read-Calls).Count -eq 0) 'second selection run was not HIT or listed tests'
            if ($exclude) { Assert-That ($hit.StdOut -match 'HIT:.*excluding') 'HIT exclusion display missing' }
        }
    }
    $receipts = @(Get-ChildItem -LiteralPath $store -Filter '*.json' | ForEach-Object { ConvertFrom-Json ([IO.File]::ReadAllText($_.FullName)) })
    Assert-That (@($receipts | Where-Object { $_.PSObject.Properties['excluded_release_only'] -and $_.excluded_release_only -eq $names.Count }).Count -eq 2) 'excluded count missing in receipt'
    foreach ($receipt in $receipts) {
        if ($receipt.command -contains 'all()') { Assert-That (-not $receipt.PSObject.Properties['excluded_release_only']) 'full receipt contains an exclusion count' }
    }
    Write-Host '[test-lib-preflight] default key unchanged; full/excluded MISS/HIT in both directions; count/display PASS'

    foreach ($settings in @(@{ MissingNames = @($names[0]) }, @{ MissingNames = @($names[0], $names[-1]) }, @{ ListExit = 37 }, @{ ListThrows = $true })) {
        $probe = Run-Wrapper -Arguments @('-ExcludeReleaseOnly', '-Force') -Settings $settings
        $calls = @(Read-Calls)
        Assert-That ($probe.ExitCode -eq 7 -and $calls.Count -eq 2 -and $calls[1].StartsWith('nextest list ')) 'invalid list result reached nextest run'
        if ($settings.ContainsKey('MissingNames')) {
            foreach ($name in $settings.MissingNames) { Assert-That ($probe.StdOut.Contains("Unmatched release-only test: $name")) "missing name hidden: $name" }
        }
    }
    Write-Host '[test-lib-preflight] unmatched names, list failure and launch error stop before run with exit 7 PASS'

    # Names present only in skipped rows must remain unmatched, including ANSI,
    # verbose metadata and trailing whitespace. Other matching rows stay valid.
    $skippedNames = @($names[0], $names[1], $names[3])
    $probe = Run-Wrapper -Arguments @('-ExcludeReleaseOnly', '-Force') -Settings @{ SkippedNames = $skippedNames }
    $calls = @(Read-Calls)
    Assert-That ($probe.ExitCode -eq 7 -and $calls.Count -eq 2 -and $calls[0].StartsWith('check ') -and $calls[1].StartsWith('nextest list ')) 'skipped-only names reached nextest run or returned wrong exit code'
    $unmatchedLines = @($probe.StdOut -split '\r?\n' | Where-Object { $_.StartsWith('[test-lib-full] Unmatched release-only test:') })
    Assert-That ($unmatchedLines.Count -eq $skippedNames.Count) 'matching ANSI/verbose rows were incorrectly rejected'
    foreach ($name in $skippedNames) {
        Assert-That ($unmatchedLines -ccontains "[test-lib-full] Unmatched release-only test: $name") "skipped-only name was accepted: $name"
    }
    Write-Host '[test-lib-preflight] skipped-only ANSI/verbose/plain names exit 7 before run; matching rows still accepted PASS'

    foreach ($badList in @("$($names[0])`n$($names[0])", 'bad::name()', "# comments only`n`n", $null)) {
        if ($null -eq $badList) { [IO.File]::Delete($listPath) } else { Fixture-Text $listPath $badList }
        $probe = Run-Wrapper -Arguments @('-ExcludeReleaseOnly')
        Assert-That ($probe.ExitCode -eq 7 -and @(Read-Calls).Count -eq 0 -and $probe.StdOut.Contains('.config/nextest-release-only.txt')) 'malformed/missing file did not stop before check/list/run'
    }
    Fixture-Text $listPath $validList
    Write-Host '[test-lib-preflight] duplicate, invalid name, empty and missing list exit 7 without Cargo PASS'

    $probe = Run-Wrapper -Arguments @('-ExcludeReleaseOnly', '-Features', 'extra,test-script', '-NoDefaultFeatures', '-CargoProfile', 'dev', '-NextestProfile', 'custom', '-Force') -Settings @{ LedgerFailure = $true }
    $calls = @(Read-Calls)
    Assert-That ($probe.ExitCode -eq 0 -and $calls.Count -eq 4 -and $calls[1].Contains('--features extra,test-script --no-default-features --cargo-profile dev --profile custom --color never --ignore-default-filter --run-ignored default') -and $calls[3].Contains("-E $excludeExpression --features extra,test-script --no-default-features --cargo-profile dev --profile custom")) 'excluded fallback/profile/features selection changed'
    Assert-That ($probe.StdOut -match 'PASS:.*without a ledger; excluding') 'excluded fallback PASS display missing'
    $splitRejected = $false
    try { Assert-FilterArgument (@('nextest', 'run', '-E') + ($excludeExpression -split ' ')) $excludeExpression }
    catch { $splitRejected = $true }
    Assert-That $splitRejected 'argument boundary assertion accepted a split expression'
    Write-Host '[test-lib-preflight] ANSI/verbose list names; color/profile; argument boundaries; standalone start and legacy default output/receipt PASS'
    Write-Host '[test-lib-preflight] exclusion fallback shares selection/profile/features PASS'

    $expectedModules = @('cases_preferences', 'cases_stage2_early', 'cases_stage2_extra',
        'cases_stage2_late', 'cases_stage2_late_animation', 'cases_stage2_late_export',
        'cases_stage2_late_more', 'cases_stage2_late_remaining', 'cases_stage2_late_viewer') |
        ForEach-Object { 'app::tests::dialog_stability::' + $_ + '::*' }
    $productionModules = @($productionList -split '\r?\n' | ForEach-Object { $_.Trim() } |
        Where-Object { $_.EndsWith('::*', [StringComparison]::Ordinal) })
    Assert-That ($productionModules.Count -eq $expectedModules.Count) 'production module selector count changed'
    foreach ($module in $expectedModules) {
        Assert-That ($productionModules -ccontains $module) "production module selector missing: $module"
    }
    Assert-That (-not ($productionModules -match '::cases_[ab]::\*$')) 'Stage 1 was excluded'

    # The list mock deliberately includes unrelated names: only an anchored ::
    # boundary can select scope descendants without selecting scope_extra.
    $moduleList = "fixture::scope::*`nfixture::named"
    $moduleExpression = 'test(/^fixture::scope::/) | test(=fixture::named)'
    $moduleNames = @('fixture::scope::first', 'fixture::scope::nested::second',
        'fixture::named', 'fixture::scope_extra::unrelated', 'other::fixture::scope::unrelated')
    Fixture-Text $listPath $moduleList
    $moduleArguments = @('-ExcludeReleaseOnly', '-Features', 'module-selection')
    $moduleSettings = @{ ListNames = $moduleNames }
    $probe = Run-Wrapper -Arguments $moduleArguments -Settings $moduleSettings -ListExpression $moduleExpression
    $calls = @(Read-Calls)
    Assert-That ($probe.ExitCode -eq 0 -and $calls.Count -eq 4 -and $probe.StdOut.Contains('MISS')) "module selection failed: $($probe.StdOut) $($probe.StdErr)"
    Assert-That ($probe.StdOut.Contains('excluding 3 release-only tests from 2 entries') -and $probe.StdOut.Contains('modules: fixture::scope::*=2')) 'module entry/test counts missing from PASS output'
    $moduleCommand = @('nextest-run-v2-with-non-test-check', 'check', '-p', 'mimageviewer', '--lib', '--bins',
        '--features', 'module-selection', 'then-nextest', '-p', 'mimageviewer', '--lib', '-E', "all() - ($moduleExpression)",
        '--features', 'module-selection', 'test', 'default', 'ignore-default-filter', 'run-ignored=default',
        'retries=0', 'fail-fast=false', 'exclude-release-only', 'exclude-release-only-modules-v1')
    $moduleKey = Get-MivTextHash (($moduleCommand -join "`n") + "`nmock-source`nmock-environment`nmock-runtime")
    $moduleReceiptPath = Join-Path $store ($moduleKey + '.json')
    Assert-That ([IO.File]::Exists($moduleReceiptPath)) 'module selection command identity marker missing'
    $moduleReceipt = ConvertFrom-Json ([IO.File]::ReadAllText($moduleReceiptPath))
    Assert-That ($moduleReceipt.excluded_release_only -eq 3 -and $moduleReceipt.release_only_entry_count -eq 2 -and
        $moduleReceipt.release_only_module_counts.'fixture::scope::*' -eq 2) 'module receipt has wrong entry/test/module counts'
    $hit = Run-Wrapper -Arguments $moduleArguments -Settings @{ ListExit = 37 } -ListExpression $moduleExpression
    Assert-That ($hit.ExitCode -eq 0 -and @(Read-Calls).Count -eq 0 -and $hit.StdOut.Contains('HIT:') -and
        $hit.StdOut.Contains('excluding 3 release-only tests from 2 entries') -and $hit.StdOut.Contains('fixture::scope::*=2')) 'module HIT lost receipt counts or called Cargo'
    # A receipt without usable module counts must validate the actual list again.
    $moduleReceipt.release_only_module_counts = $null
    Fixture-Text $moduleReceiptPath ($moduleReceipt | ConvertTo-Json -Depth 8)
    $probe = Run-Wrapper -Arguments $moduleArguments -Settings $moduleSettings -ListExpression $moduleExpression
    Assert-That ($probe.ExitCode -eq 0 -and @(Read-Calls).Count -eq 4 -and $probe.StdOut.Contains('MISS')) 'incomplete module receipt was reused'
    Write-Host '[test-lib-preflight] anchored module/nested names, counts, receipt identity and verified HIT PASS'

    foreach ($settings in @(
        @{ ListNames = @('fixture::scope_extra::first', 'other::fixture::scope::first', 'Fixture::scope::first', 'fixture::named') },
        @{ ListNames = $moduleNames; SkippedNames = @('fixture::scope::first', 'fixture::scope::nested::second') })) {
        $probe = Run-Wrapper -Arguments ($moduleArguments + '-Force') -Settings $settings -ListExpression $moduleExpression
        Assert-That ($probe.ExitCode -eq 7 -and @(Read-Calls).Count -eq 2 -and
            $probe.StdOut.Contains('Unmatched release-only module: fixture::scope::*')) 'zero/skipped-only module matched a similar module or started tests'
    }
    # Duplicate output rows are one actual test, not an inflated exclusion count.
    $probe = Run-Wrapper -Arguments ($moduleArguments + '-Force') -Settings @{ ListNames = $moduleNames + $moduleNames } -ListExpression $moduleExpression
    Assert-That ($probe.ExitCode -eq 0 -and $probe.StdOut.Contains('excluding 3 release-only tests from 2 entries')) 'duplicate list rows inflated module counts'
    Write-Host '[test-lib-preflight] zero-match, similar module and skipped-only module exit 7; actual test dedup PASS'

    $invalidLists = @('fixture::scope*', 'fixture::*::name', 'fixture::scope::**',
        'fixture::scope::*x', '*', '::*', 'fixture::scope::', 'fixture::scope::* # inline comment',
        "fixture::scope::*`nfixture::scope::*", "fixture::scope::*`nfixture::scope::first",
        "fixture::scope::first`nfixture::scope::*", "fixture::scope::*`nfixture::scope::nested::*",
        "fixture::scope::nested::*`nfixture::scope::*")
    foreach ($badList in $invalidLists) {
        Fixture-Text $listPath $badList
        $probe = Run-Wrapper -Arguments @('-ExcludeReleaseOnly')
        Assert-That ($probe.ExitCode -eq 7 -and @(Read-Calls).Count -eq 0) "invalid/duplicate/overlapping selector reached Cargo: $badList"
    }
    Write-Host '[test-lib-preflight] invalid wildcard, duplicate module, name/module and nested-module overlap exit 7 PASS'

    Fixture-Text $listPath "fixture::scope::*`nfixture::scope_extra::*"
    $adjacentExpression = 'test(/^fixture::scope::/) | test(/^fixture::scope_extra::/)'
    $probe = Run-Wrapper -Arguments @('-ExcludeReleaseOnly', '-Force') -Settings @{
        ListNames = @('fixture::scope::first', 'fixture::scope_extra::second') } -ListExpression $adjacentExpression
    Assert-That ($probe.ExitCode -eq 0 -and $probe.StdOut.Contains('fixture::scope::*=1, fixture::scope_extra::*=1')) 'adjacent module prefixes were treated as overlapping'
    Fixture-Text $listPath 'fixture::*'
    $probe = Run-Wrapper -Arguments @('-ExcludeReleaseOnly', '-Force') -Settings @{
        ListNames = @('fixture::first') } -ListExpression 'test(/^fixture::/)'
    Assert-That ($probe.ExitCode -eq 0 -and $probe.StdOut.Contains('excluding 1 release-only tests from 1 entries')) 'root module selector rejected'
    Fixture-Text $listPath $moduleList
    $probe = Run-Wrapper -Arguments @('-ExcludeReleaseOnly', '-Force', '-Features', 'module-fallback',
        '-CargoProfile', 'dev', '-NextestProfile', 'custom') -Settings @{
        ListNames = $moduleNames; LedgerFailure = $true } -ListExpression $moduleExpression
    $calls = @(Read-Calls)
    Assert-That ($probe.ExitCode -eq 0 -and $calls.Count -eq 4 -and $calls[1].Contains('--cargo-profile dev --profile custom') -and
        $calls[3].Contains('--cargo-profile dev --profile custom') -and $probe.StdOut.Contains('without a ledger; excluding 3 release-only tests from 2 entries') -and
        $probe.StdOut.Contains('fixture::scope::*=2')) 'module no-ledger fallback lost counts/selection/profiles'
    Fixture-Text $listPath $validList
    Write-Host '[test-lib-preflight] adjacent/root modules and module no-ledger fallback PASS'
    Write-Host "[test-lib-preflight] PASS; fixture/logs: $fixture"
} catch {
    Write-Host "[test-lib-preflight] FAIL: $_"
    Write-Host "[test-lib-preflight] fixture/logs: $fixture"
    exit 1
}
exit 0
