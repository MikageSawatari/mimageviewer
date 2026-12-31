# Noninteractive tests. No application or Sandbox is launched.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Judge.ps1')

$script:checks = 0
function Assert-ComboTest {
    param([bool]$Condition, [string]$Message)
    $script:checks++
    if (-not $Condition) { throw "FAILED: $Message" }
}
function New-TestExitRecord {
    param([string]$Path = 'run-native-return', $Kind = 'Success', [int]$Code = 0)
    $trigger = if ($Path -cin @('run-native-return', 'run-native-error')) { $null } else { 'close-request' }
    return [pscustomobject]@{
        schema = 1; path = $Path; exit_code = $Code; finished_kind = $Kind
        trigger = $trigger; pid = 123; written_at_utc = '2026-11-08T00:01:02.345Z'
    }
}
function New-TestFacts {
    param([hashtable]$Changes = @{})
    $values = @{
        ExitCode = [int64]0; KilledByRunner = $false
        ExitRecord = (New-TestExitRecord); ExitRecordStatus = 'Valid'; ExitRecordError = $null
        PanicRecords = @(); PanicCount = 0; KnownPanicCount = 0; RegressionPanicCount = 0
        HangDetected = $false; HasDump = $false; DumpFiles = @()
    }
    foreach ($name in $Changes.Keys) { $values[$name] = $Changes[$name] }
    return [pscustomobject]$values
}
function Assert-TestVerdict {
    param([string]$Name, [string]$Expected, [hashtable]$Changes = @{}, [string]$Reason = '')
    $facts = New-TestFacts $Changes
    $result = Get-ComboVerdict $facts
    Assert-ComboTest ($result.Verdict -ceq $Expected) "$Name verdict: expected $Expected, got $($result.Verdict)"
    Assert-ComboTest ($result.ExitCode -eq $facts.ExitCode) "$Name preserves raw exit code"
    Assert-ComboTest ($result.Reasons -is [array] -and $result.Reasons.Count -gt 0) "$Name reasons array"
    if ($Reason) { Assert-ComboTest (($result.Reasons -join '; ') -match $Reason) "$Name reason: $Reason" }
}

$testRoot = $null
try {
    Assert-TestVerdict 'normal success' 'Success'
    Assert-TestVerdict 'native error before script outcome' 'Environment' @{
        ExitCode = [int64]2; ExitRecord = (New-TestExitRecord 'run-native-error' $null 2)
    } 'run_native returned an error'
    Assert-TestVerdict 'native error after success cannot succeed' 'Environment' @{
        ExitRecord = (New-TestExitRecord 'run-native-error')
    } 'run_native returned an error'
    Assert-TestVerdict 'native error after success exits 2 and retains Success' 'Environment' @{
        ExitCode = [int64]2; ExitRecord = (New-TestExitRecord 'run-native-error' 'Success' 2)
    } 'run_native returned an error'
    Assert-TestVerdict 'native error preserves script failure' 'Failure' @{
        ExitCode = [int64]1; ExitRecord = (New-TestExitRecord 'run-native-error' 'ScriptFailure' 1)
    }
    Assert-TestVerdict 'native error with panic' 'Failure' @{
        PanicCount = 1; ExitRecord = (New-TestExitRecord 'run-native-error')
    }
    Assert-TestVerdict 'native error with hang' 'Failure' @{
        HangDetected = $true; ExitRecord = (New-TestExitRecord 'run-native-error')
    }
    Assert-TestVerdict 'native error with runner kill' 'Failure' @{
        ExitCode = [int64](-1); KilledByRunner = $true; ExitRecord = (New-TestExitRecord 'run-native-error')
    }
    Assert-TestVerdict 'native error with dump' 'Crash' @{
        HasDump = $true; ExitRecord = (New-TestExitRecord 'run-native-error')
    }
    Assert-TestVerdict 'dump wins over success' 'Crash' @{ HasDump = $true }
    Assert-TestVerdict 'unsigned native crash without record' 'Crash' @{
        ExitCode = [int64]3221225477; ExitRecord = $null; ExitRecordStatus = 'Missing'
    } '3221225477'
    Assert-TestVerdict 'signed native crash' 'Crash' @{ ExitCode = [int64](-1073741819) } '-1073741819'
    Assert-TestVerdict 'panic wins over success' 'Failure' @{ PanicCount = 1 }
    Assert-TestVerdict 'known panic stays failure' 'Failure' @{ PanicCount = 1; KnownPanicCount = 1 } 'known'
    Assert-TestVerdict 'fixed panic is regression' 'Failure' @{
        PanicCount = 1; KnownPanicCount = 1; RegressionPanicCount = 1
    } 'regression'
    Assert-TestVerdict 'hang wins over success' 'Failure' @{ HangDetected = $true }
    Assert-TestVerdict 'runner kill is not native crash' 'Failure' @{ KilledByRunner = $true; ExitCode = [int64](-1) } 'timeout kill'
    Assert-TestVerdict 'dump wins over kill' 'Crash' @{ KilledByRunner = $true; ExitCode = [int64](-1); HasDump = $true }
    Assert-TestVerdict 'exit 1 wins over missing record' 'Failure' @{
        ExitCode = [int64]1; ExitRecord = $null; ExitRecordStatus = 'Missing'
    }
    Assert-TestVerdict 'forced shutdown after success' 'ShutdownHang' @{
        ExitRecord = (New-TestExitRecord 'forced-watchdog')
    } 'finished_kind=Success'
    Assert-TestVerdict 'forced shutdown exit 1' 'Failure' @{
        ExitCode = [int64]1; ExitRecord = (New-TestExitRecord 'forced-watchdog' 'ScriptFailure' 1)
    }
    Assert-TestVerdict 'forced shutdown exit 2' 'ShutdownHang' @{
        ExitCode = [int64]2; ExitRecord = (New-TestExitRecord 'forced-watchdog' 'EnvironmentFailure' 2)
    } 'finished_kind=EnvironmentFailure'
    Assert-TestVerdict 'forced shutdown unfinished script' 'ShutdownHang' @{
        ExitRecord = (New-TestExitRecord 'forced-watchdog' $null)
    } 'finished_kind=null'
    Assert-TestVerdict 'panic wins over forced shutdown' 'Failure' @{
        PanicCount = 1; ExitRecord = (New-TestExitRecord 'forced-watchdog')
    }
    Assert-TestVerdict 'exit 2' 'Environment' @{ ExitCode = [int64]2 }
    Assert-TestVerdict 'watchdog spawn failure' 'Environment' @{
        ExitCode = [int64]2; ExitRecord = (New-TestExitRecord 'watchdog-spawn-failed' 'Success' 2)
    }
    Assert-TestVerdict 'missing record is not success' 'Environment' @{ ExitRecordStatus = 'Missing'; ExitRecord = $null }
    Assert-TestVerdict 'corrupt record is not success' 'Environment' @{ ExitRecordStatus = 'Invalid'; ExitRecord = $null }
    Assert-TestVerdict 'unexpected path is not success' 'Environment' @{ ExitRecord = (New-TestExitRecord 'other') }
    Assert-TestVerdict 'unknown result is not success' 'Environment' @{ ExitRecord = (New-TestExitRecord 'run-native-return' $null) }
    Assert-TestVerdict 'failed result cannot become success' 'Environment' @{ ExitRecord = (New-TestExitRecord 'run-native-return' 'ScriptFailure' 1) }
    Assert-TestVerdict 'record exit disagreement' 'Environment' @{ ExitRecord = (New-TestExitRecord 'run-native-return' 'Success' 1) }
    Assert-TestVerdict 'panic wins over environment' 'Failure' @{
        ExitCode = [int64]2; PanicCount = 1; ExitRecordStatus = 'Invalid'
    }
    Assert-TestVerdict 'crash wins over all lower rows' 'Crash' @{
        ExitCode = [int64]1; HasDump = $true; KilledByRunner = $true; PanicCount = 1
        HangDetected = $true; ExitRecord = (New-TestExitRecord 'forced-watchdog')
    }

    $parent = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\target\combo-judge-tests'))
    $testRoot = Join-Path $parent ([Guid]::NewGuid().ToString('N'))
    $data = Join-Path $testRoot 'data'; $evidence = Join-Path $testRoot 'evidence'; $dump = Join-Path $testRoot 'dumps'
    $logs = Join-Path $data 'logs\v2'
    foreach ($dir in @($logs, $evidence, $dump)) { $null = [IO.Directory]::CreateDirectory($dir) }
    $ackFile = Join-Path $testRoot 'ack.tsv'
    $arguments = @{ DataDir = $data; EvidenceDir = $evidence; DumpDir = $dump; ExitCode = [int64]0
        KilledByRunner = $false; AckFile = $ackFile }
    $facts = Get-ComboRunFacts @arguments
    Assert-ComboTest ($facts.ExitRecordStatus -ceq 'Missing' -and $null -eq $facts.ExitRecord) 'facts missing record'
    Assert-ComboTest ($facts.PanicCount -eq 0 -and -not $facts.HangDetected -and -not $facts.HasDump) 'facts empty logs/dumps'
    Assert-ComboTest ((Get-ComboVerdict $facts).Verdict -ceq 'Environment') 'empty trial is environment'

    $recordFile = Join-Path $evidence 'exit-record.json'
    [IO.File]::WriteAllText($recordFile, ((New-TestExitRecord) | ConvertTo-Json))
    $facts = Get-ComboRunFacts @arguments
    Assert-ComboTest ($facts.ExitRecordStatus -ceq 'Valid') 'facts valid JSON'
    Assert-ComboTest ((Get-ComboVerdict $facts).Verdict -ceq 'Success') 'facts normal trial'

    foreach ($kind in @($null, 'Success')) {
        $code = 2
        [IO.File]::WriteAllText($recordFile, ((New-TestExitRecord 'run-native-error' $kind $code) | ConvertTo-Json))
        $arguments.ExitCode = [int64]$code
        $facts = Get-ComboRunFacts @arguments
        Assert-ComboTest ($facts.ExitRecordStatus -ceq 'Valid') 'facts accept run-native-error'
        Assert-ComboTest ((Get-ComboVerdict $facts).Verdict -ceq 'Environment') 'native error facts never succeed'
    }
    $arguments.ExitCode = [int64]0

    foreach ($bad in @('{broken', 'null', '[]', '{}', '{"schema":1}')) {
        [IO.File]::WriteAllText($recordFile, $bad)
        $facts = Get-ComboRunFacts @arguments
        Assert-ComboTest ($facts.ExitRecordStatus -ceq 'Invalid' -and $facts.ExitRecordError) "facts corrupt: $bad"
        Assert-ComboTest ((Get-ComboVerdict $facts).Verdict -ceq 'Environment') "corrupt never succeeds: $bad"
    }
    foreach ($change in @(
        @{ schema = 2 }, @{ path = 'other' }, @{ path = 'RUN-NATIVE-RETURN' }, @{ exit_code = '0' },
        @{ finished_kind = 'success' }, @{ pid = 0 }, @{ written_at_utc = 'yesterday' },
        @{ written_at_utc = '2026-02-31T00:00:00Z' }, @{ trigger = 'unexpected' }
    )) {
        $record = New-TestExitRecord
        foreach ($name in $change.Keys) { $record.$name = $change[$name] }
        [IO.File]::WriteAllText($recordFile, ($record | ConvertTo-Json))
        $facts = Get-ComboRunFacts @arguments
        Assert-ComboTest ($facts.ExitRecordStatus -ceq 'Invalid') "facts schema validation: $($change.Keys)"
    }
    $record = New-TestExitRecord 'forced-watchdog' 'Success'
    [IO.File]::WriteAllText($recordFile, ($record | ConvertTo-Json))
    Assert-ComboTest ((Get-ComboVerdict (Get-ComboRunFacts @arguments)).Verdict -ceq 'ShutdownHang') 'facts forced shutdown'
    [IO.File]::WriteAllText($recordFile, ((New-TestExitRecord) | ConvertTo-Json))

    $panicBak = Join-Path $logs 'panic.log.bak'; $panicLog = Join-Path $logs 'panic.log'
    $fixedLocation = 'fixed.rs:10:2'; $knownLocation = 'known.rs:20:3'
    [IO.File]::WriteAllText($ackFile, "$fixedLocation`tindex-out-of-bounds`tfixed`tnote`n$knownLocation`tunwrap`tfiled`tnote`n")
    [IO.File]::WriteAllText($panicBak, "[SystemTime { intervals: 134000000000000000 }] PANIC at ${fixedLocation}: index-out-of-bounds len=123 index=456`nbacktrace ignored`n")
    [IO.File]::WriteAllText($panicLog, "unrelated`n[SystemTime { intervals: 134000000010000000 }] PANIC at ${knownLocation}: unwrap`n[SystemTime { intervals: 134000000020000000 }] PANIC at new.rs:30:4: expect`nUI THREAD HANG suspected`n")
    $facts = Get-ComboRunFacts @arguments
    Assert-ComboTest ($facts.PanicCount -eq 3 -and $facts.PanicRecords.Count -eq 3) 'facts counts both panic generations'
    Assert-ComboTest ($facts.PanicRecords[0].Source -ceq 'panic.log.bak') 'facts old generation first'
    Assert-ComboTest ($facts.PanicRecords[0].Fingerprint -ceq "$fixedLocation`tindex-out-of-bounds") 'shared panic normalization'
    Assert-ComboTest ($facts.KnownPanicCount -eq 2 -and $facts.RegressionPanicCount -eq 1) 'facts known and fixed regression counts'
    Assert-ComboTest ($facts.HangDetected) 'facts hang marker'
    Assert-ComboTest ((Get-ComboVerdict $facts).Verdict -ceq 'Failure') 'facts panic beats valid success'

    # Default AckFile must follow the defining Judge file, not its caller or CWD.
    $defaultRepo = Join-Path $testRoot 'default-judge-repo'
    $defaultCombo = Join-Path $defaultRepo 'scripts\combo'
    $null = New-Item -ItemType Directory -Path $defaultCombo, (Join-Path $defaultRepo 'docs') -Force
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Judge.ps1') -Destination $defaultCombo
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\panic-log-functions.ps1') -Destination (Join-Path $defaultRepo 'scripts\panic-log-functions.ps1')
    Copy-Item -LiteralPath $ackFile -Destination (Join-Path $defaultRepo 'docs\panic-acknowledged.tsv')
    Push-Location -LiteralPath $testRoot
    try {
        $defaultOutput = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'tests\Invoke-DefaultInputs.ps1') -Mode Judge -ComboRoot $defaultCombo -DataDir $data -EvidenceDir $evidence -DumpDir $dump
        Assert-ComboTest ($LASTEXITCODE -eq 0) 'Judge defaults through -File child and foreign dot-source location'
        $defaultFacts = $defaultOutput | ConvertFrom-Json
        Assert-ComboTest ($defaultFacts.Count -eq 3) 'direct, nested-scope and CommandInfo invocation results'
        foreach ($result in $defaultFacts) {
            Assert-ComboTest ($result.panic_count -eq 3 -and $result.known -eq 2 -and $result.regression -eq 1) 'omitted AckFile uses defining-file acknowledgement table'
        }
    } finally { Pop-Location }

    [IO.File]::WriteAllText((Join-Path $dump 'crash.dmp'), 'fake dump')
    [IO.File]::WriteAllText((Join-Path $dump 'not-a-dump.txt'), 'ignored')
    $arguments.ExitCode = [int64](-1); $arguments.KilledByRunner = $true
    $facts = Get-ComboRunFacts @arguments
    Assert-ComboTest ($facts.HasDump -and $facts.DumpFiles.Count -eq 1) 'facts dump detection'
    Assert-ComboTest ((Get-ComboVerdict $facts).Verdict -ceq 'Crash') 'facts dump beats runner kill'

    # Compare the unchanged release gate behavior on the same synthetic records.
    $gate = Join-Path $PSScriptRoot '..\check-panic-log.ps1'
    $output = & powershell -NoProfile -ExecutionPolicy Bypass -File $gate -LogDir $logs -AckFile $ackFile -List
    Assert-ComboTest ($LASTEXITCODE -eq 0 -and ($output -join ' ') -match '3 in 3 distinct kinds') 'existing panic gate list'
    $output = & powershell -NoProfile -ExecutionPolicy Bypass -File $gate -LogDir $logs -AckFile $ackFile
    Assert-ComboTest ($LASTEXITCODE -eq 1 -and ($output -join ' ') -match 'UNDISPOSITIONED PANICS: 1') 'existing panic gate unknown'
    [IO.File]::WriteAllText($panicLog, '')
    $output = & powershell -NoProfile -ExecutionPolicy Bypass -File $gate -LogDir $logs -AckFile $ackFile
    Assert-ComboTest ($LASTEXITCODE -eq 0 -and ($output -join ' ') -match 'every recorded panic has a disposition') 'existing panic gate known fixed still dispositioned'

    [IO.File]::WriteAllText($panicBak, 'UI THREAD HANG suspected')
    Assert-ComboTest ((Get-ComboRunFacts @arguments).HangDetected) 'hang in rotated panic log'
    [IO.File]::WriteAllText($panicBak, '')
    [IO.File]::WriteAllText((Join-Path $logs 'native-exception.log'), 'first-chance exception')
    $arguments.DumpDir = Join-Path $testRoot 'absent-dumps'
    $arguments.ExitCode = [int64]0; $arguments.KilledByRunner = $false
    $facts = Get-ComboRunFacts @arguments
    Assert-ComboTest ((Get-ComboVerdict $facts).Verdict -ceq 'Success') 'native exception alone is not failure'
    $arguments.DataDir = Join-Path $testRoot 'absent-data'
    Assert-ComboTest ((Get-ComboVerdict (Get-ComboRunFacts @arguments)).Verdict -ceq 'Environment') 'missing log directory must not succeed'
    $null = & powershell -NoProfile -ExecutionPolicy Bypass -File $gate -LogDir (Join-Path $testRoot 'absent-logs') -AckFile $ackFile
    Assert-ComboTest ($LASTEXITCODE -ne 0) 'panic gate missing directory fails'

    Write-Host "PASS: $script:checks checks"
} catch {
    Write-Host $_.Exception.Message
    Write-Host $_.ScriptStackTrace
    exit 1
} finally {
    if ($testRoot -and (Test-Path -LiteralPath $testRoot)) {
        $resolved = [IO.Path]::GetFullPath($testRoot)
        if (-not $resolved.StartsWith($parent + '\', [StringComparison]::OrdinalIgnoreCase)) {
            throw 'Refusing cleanup outside the test parent.'
        }
        $reparse = @(Get-ChildItem -LiteralPath $resolved -Force -Recurse | Where-Object {
            $_.Attributes -band [IO.FileAttributes]::ReparsePoint
        })
        if ($reparse.Count -gt 0 -or ((Get-Item -LiteralPath $resolved).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Refusing cleanup through a reparse point.'
        }
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
exit 0
