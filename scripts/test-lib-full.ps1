# Check non-test targets, then run all library tests or reuse a verified receipt.
[CmdletBinding()]
param(
    [string[]] $Features = @(),
    [switch] $NoDefaultFeatures,
    [ValidatePattern('^[A-Za-z0-9_-]+$')] [string] $CargoProfile = 'test',
    [ValidatePattern('^[A-Za-z0-9_-]+$')] [string] $NextestProfile = 'default',
    [ValidateRange(1, 2147483647)] [int] $MinimumTests = 9000,
    [switch] $Force,
    [switch] $ExcludeReleaseOnly,
    [string] $RepoRoot = ''
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'test-tools-common.ps1')
if (-not $RepoRoot) { $RepoRoot = Join-Path $PSScriptRoot '..' }
$RepoRoot = (Resolve-Path -LiteralPath $RepoRoot).Path.TrimEnd('\', '/')
$releaseOnlyPath = '.config/nextest-release-only.txt'
$releaseOnlyNames = @()
$exclusionDisplay = ''
if ($ExcludeReleaseOnly) {
    try {
        $seen = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::Ordinal)
        $releaseOnlyNames = @(
            foreach ($line in [IO.File]::ReadAllLines((Join-Path $RepoRoot $releaseOnlyPath))) {
                $name = $line.Trim()
                if (-not $name -or $name.StartsWith('#')) { continue }
                if ($name -cnotmatch '^[A-Za-z_][A-Za-z0-9_]*(::[A-Za-z_][A-Za-z0-9_]*)+$') { throw "Invalid test name: $name" }
                if (-not $seen.Add($name)) { throw "Duplicate test name: $name" }
                $name
            }
        )
        if ($releaseOnlyNames.Count -eq 0) { throw 'Release-only list is empty' }
    } catch {
        Write-Host "[test-lib-full] FAIL: $releaseOnlyPath`: $_"
        exit 7
    }
    $releaseOnlyExpression = ($releaseOnlyNames | ForEach-Object { "test(=$_)" }) -join ' | '
    $exclusionDisplay = "; excluding $($releaseOnlyNames.Count) release-only tests ($releaseOnlyPath)"
    Write-Host "[test-lib-full] excluding $($releaseOnlyNames.Count) release-only tests ($releaseOnlyPath)"
}
$auditExit = Invoke-MivViewerContextAudit $RepoRoot
if ($auditExit -ne 0) { exit $auditExit }
& (Join-Path $PSScriptRoot 'setup-test-dlls.ps1') -RepoRoot $RepoRoot -CargoProfile $CargoProfile
$featureArgs = @(Get-MivFeatureArguments $Features -NoDefaultFeatures:$NoDefaultFeatures)
$nonTestCheckArgs = @('check', '-p', 'mimageviewer', '--lib', '--bins') + $featureArgs
$selection = @('-p', 'mimageviewer', '--lib', '-E', 'all()')
if ($ExcludeReleaseOnly) { $selection[-1] = "all() - ($releaseOnlyExpression)" }
$store = Join-Path $RepoRoot 'target/test-lib-full'
$sourceId = $null
$key = $null
try {
    $sourceId = Get-MivSourceId $RepoRoot -ForceHash:$Force
    $environmentId = Get-MivEnvironmentId $RepoRoot
    $runtimeId = Get-MivNativeRuntimeId $RepoRoot $CargoProfile
    # Old receipts did not verify cfg(not(test)); never reuse them for this gate.
    $commandId = @('nextest-run-v2-with-non-test-check') + $nonTestCheckArgs + @('then-nextest') + $selection + $featureArgs + @($CargoProfile, $NextestProfile, 'ignore-default-filter', 'run-ignored=default', 'retries=0', 'fail-fast=false')
    if ($ExcludeReleaseOnly) { $commandId += 'exclude-release-only' }
    $key = Get-MivTextHash (($commandId -join "`n") + "`n$sourceId`n$environmentId`n$runtimeId")
    $receiptPath = Join-Path $store ($key + '.json')
    if (-not $Force -and [IO.File]::Exists($receiptPath)) {
        try {
            $receipt = ConvertFrom-Json ([IO.File]::ReadAllText($receiptPath))
            if ($receipt.schema -eq 1 -and $receipt.key -eq $key -and $receipt.source -eq $sourceId -and $receipt.exit_code -eq 0 -and $receipt.executed -ge $MinimumTests -and $receipt.failed -eq 0 -and [IO.File]::Exists($receipt.junit)) {
                $verified = Get-MivJUnitSummary $receipt.junit
                if ($verified.Executed -eq $receipt.executed -and $verified.Passed -eq $receipt.passed -and $verified.Failed -eq 0) {
                    Write-Host "[test-lib-full] HIT: $($receipt.executed) passed, $($receipt.skipped) skipped; $($receipt.test_seconds)s; $($receipt.completed_utc)$exclusionDisplay"
                    Write-Host "[test-lib-full] source=$sourceId"
                    Write-Host "[test-lib-full] command: $($receipt.command -join ' ')"
                    Write-Host "[test-lib-full] receipt: $receiptPath"
                    Write-Host "[test-lib-full] logs: $($receipt.run_directory)"
                    exit 0
                }
            }
        } catch { Write-Warning "Cannot reuse receipt: $_" }
    }
} catch { Write-Warning "Source/receipt unavailable; tests will run without reuse: $_"; $key = $null }
Write-Host "[test-lib-full] MISS (or -Force); source=$sourceId"
if ($key -and [IO.File]::Exists($receiptPath)) {
    # A failed forced rerun must not leave an older success reusable.
    try { [IO.File]::Delete($receiptPath) }
    catch { Write-Warning "Cannot invalidate prior receipt; do not reuse it after this rerun: $_"; $key = $null }
}
# Keep this before ledger preparation so the no-ledger fallback also checks.
Write-Host "[test-lib-full] cargo $($nonTestCheckArgs -join ' ')"
$checkWatch = [Diagnostics.Stopwatch]::StartNew()
$checkExit = 1
Push-Location $RepoRoot
try {
    $savedErrorActionPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    # Native stderr must remain visible without becoming a terminating PS5 error.
    # Leave failure set if Cargo cannot start and LASTEXITCODE is not updated.
    # Do not create a script-local variable hiding native global exit updates.
    $global:LASTEXITCODE = 1
    & cargo @nonTestCheckArgs
    $checkExit = $global:LASTEXITCODE
} catch { Write-Host "[test-lib-full] Cannot complete non-test check: $_" }
finally {
    $ErrorActionPreference = $savedErrorActionPreference
    Pop-Location
    $checkWatch.Stop()
    Write-Host ('[test-lib-full] non-test check: {0}s' -f $checkWatch.Elapsed.TotalSeconds.ToString('F1', [Globalization.CultureInfo]::InvariantCulture))
}
if ($checkExit -ne 0) {
    Write-Host '[test-lib-full] FAIL: non-test build did not pass; fix it and rerun. Library tests were not started.'
    exit 6
}
if ($ExcludeReleaseOnly) {
    $listArgs = @('nextest', 'list', '-p', 'mimageviewer', '--lib') + $featureArgs + @(
        '--cargo-profile', $CargoProfile, '--profile', $NextestProfile, '--color', 'never',
        '--ignore-default-filter', '--run-ignored', 'default',
        '-E', $releaseOnlyExpression, '--message-format', 'oneline')
    $listExit = 1
    $listedNames = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::Ordinal)
    Push-Location $RepoRoot
    try {
        $savedErrorActionPreference = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        $global:LASTEXITCODE = 1
        & cargo @listArgs | ForEach-Object {
            # Oneline names follow the binary id; verbose metadata follows names.
            # Verbose also includes filtered-out tests marked with (skipped).
            $plainLine = [regex]::Replace($_.ToString(), '\x1b\[[0-9;]*m', '').TrimEnd()
            if (-not $plainLine.EndsWith(' (skipped)', [StringComparison]::Ordinal)) {
                $words = $plainLine.TrimStart() -split '\s+'
                if ($words.Count -ge 2 -and $seen.Contains($words[1])) { [void] $listedNames.Add($words[1]) }
            }
        }
        $listExit = $global:LASTEXITCODE
    } catch { Write-Host "[test-lib-full] Cannot list release-only tests: $_" }
    finally { $ErrorActionPreference = $savedErrorActionPreference; Pop-Location }
    $missing = @($releaseOnlyNames | Where-Object { -not $listedNames.Contains($_) })
    foreach ($name in $missing) { Write-Host "[test-lib-full] Unmatched release-only test: $name" }
    if ($listExit -ne 0 -or $missing.Count -gt 0) {
        Write-Host '[test-lib-full] FAIL: release-only list validation failed; library tests were not started.'
        exit 7
    }
}
try { $run = New-MivTestRun $RepoRoot 'test-lib-full' $NextestProfile }
catch {
    Write-Warning "Cannot prepare receipt/log directory; running normally without a ledger: $_"
    Push-Location $RepoRoot
    try {
        $ErrorActionPreference = 'Continue'
        & cargo nextest run @selection @featureArgs --cargo-profile $CargoProfile --profile $NextestProfile --no-tests fail --ignore-default-filter --run-ignored default --retries 0 --no-fail-fast
        $fallbackExit = $global:LASTEXITCODE
        if ($fallbackExit -eq 0 -and $ExcludeReleaseOnly) { Write-Host "[test-lib-full] PASS: nextest completed without a ledger$exclusionDisplay" }
        exit $fallbackExit
    } finally { Pop-Location }
}
$result = Invoke-MivNextest $RepoRoot $selection $featureArgs $CargoProfile $NextestProfile $run
if ($result.ExitCode -ne 0) { exit $result.ExitCode }
try {
    $summary = Get-MivJUnitSummary $run.JUnit
    if ($summary.Executed -lt $MinimumTests -or $summary.Failed -ne 0) { throw "Insufficient/failed tests: executed=$($summary.Executed), failed=$($summary.Failed), minimum=$MinimumTests" }
} catch { Write-Host "[test-lib-full] FAIL: $_"; exit 2 }
Write-Host "[test-lib-full] PASS: $($summary.Executed) passed, $($summary.Skipped) skipped; $($summary.Seconds)s$exclusionDisplay"
if ($key) {
    try {
        if ((Get-MivSourceId $RepoRoot -ForceHash:$Force) -ne $sourceId -or (Get-MivEnvironmentId $RepoRoot) -ne $environmentId -or (Get-MivNativeRuntimeId $RepoRoot $CargoProfile) -ne $runtimeId) {
            Write-Warning 'Inputs changed during execution; success is not recorded for reuse.'
        } else {
            $receipt = [ordered]@{
                schema = 1; key = $key; source = $sourceId; environment = $environmentId
                native_runtime = $runtimeId
                command = $result.Command; features = $featureArgs; cargo_profile = $CargoProfile; nextest_profile = $NextestProfile
                executed = $summary.Executed; passed = $summary.Passed; failed = $summary.Failed; skipped = $summary.Skipped
                test_seconds = $summary.Seconds; wall_seconds = $result.WallSeconds
                completed_utc = [DateTime]::UtcNow.ToString('o'); exit_code = 0
                junit = $run.JUnit; run_directory = $run.Directory
            }
            if ($ExcludeReleaseOnly) { $receipt['excluded_release_only'] = $releaseOnlyNames.Count }
            [IO.File]::WriteAllText($receiptPath, ($receipt | ConvertTo-Json -Depth 8), (New-Object Text.UTF8Encoding($false)))
            Write-Host "[test-lib-full] receipt: $receiptPath"
        }
    } catch { Write-Warning "Cannot record success; test result remains PASS: $_" }
}
exit 0
