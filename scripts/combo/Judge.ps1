# Function-only nightly run judge for Windows PowerShell 5.1.
. (Join-Path $PSScriptRoot '..\panic-log-functions.ps1')

function Test-ComboExitRecord {
    param($Record)
    if ($null -eq $Record -or $Record -isnot [pscustomobject]) { return $false }
    foreach ($name in @('schema', 'path', 'exit_code', 'finished_kind', 'trigger', 'pid', 'written_at_utc')) {
        if ($Record.PSObject.Properties.Name -cnotcontains $name) { return $false }
    }
    if (($Record.schema -isnot [int] -and $Record.schema -isnot [long]) -or $Record.schema -ne 1) { return $false }
    if (@('run-native-return', 'run-native-error', 'forced-watchdog', 'watchdog-spawn-failed') -cnotcontains $Record.path) { return $false }
    if (($Record.exit_code -isnot [int] -and $Record.exit_code -isnot [long]) -or
        $Record.exit_code -lt [int]::MinValue -or $Record.exit_code -gt [int]::MaxValue) { return $false }
    if ($null -ne $Record.finished_kind -and
        @('Success', 'ScriptFailure', 'EnvironmentFailure') -cnotcontains $Record.finished_kind) { return $false }
    if ($null -ne $Record.trigger -and $Record.trigger -isnot [string]) { return $false }
    if ($Record.path -cin @('run-native-return', 'run-native-error') -and $null -ne $Record.trigger) { return $false }
    if (($Record.pid -isnot [int] -and $Record.pid -isnot [long]) -or $Record.pid -le 0) { return $false }
    if ($Record.written_at_utc -isnot [string] -or
        $Record.written_at_utc -cnotmatch '^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|\+00:00)$') { return $false }
    $parsedTime = [DateTimeOffset]::MinValue
    return [DateTimeOffset]::TryParse($Record.written_at_utc,
        [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]::None, [ref]$parsedTime)
}

function Get-ComboRunFacts {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][string]$DataDir,
        [Parameter(Mandatory = $true)][string]$EvidenceDir,
        [Parameter(Mandatory = $true)][int64]$ExitCode,
        [Parameter(Mandatory = $true)][bool]$KilledByRunner,
        [Parameter(Mandatory = $true)][string]$DumpDir,
        [string]$AckFile = (Join-Path $PSScriptRoot '..\..\docs\panic-acknowledged.tsv')
    )
    # Each trial owns a fresh DataDir; every panic in it is new to that trial,
    # including acknowledged defects. Never point this at a persistent profile.
    $record = $null; $recordStatus = 'Missing'; $recordError = $null
    $recordPath = Join-Path $EvidenceDir 'exit-record.json'
    if (Test-Path -LiteralPath $recordPath) {
        try {
            $record = Get-Content -LiteralPath $recordPath -Encoding UTF8 -Raw -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop
            if (-not (Test-ComboExitRecord $record)) { throw 'Invalid schema-1 exit record or unexpected path.' }
            $recordStatus = 'Valid'
        } catch {
            $recordStatus = 'Invalid'; $recordError = $_.Exception.Message
        }
    }

    $logDir = Join-Path $DataDir 'logs\v2'
    if (-not (Test-Path -LiteralPath $logDir -PathType Container) -and $recordStatus -eq 'Valid') {
        $recordStatus = 'Invalid'; $recordError = 'Versioned log directory not found.'
    }
    $panicRecords = @(Read-PanicRecords -Dir $logDir)
    $acknowledged = Read-Acknowledged -Path $AckFile
    $knownCount = 0; $regressionCount = 0
    foreach ($panicRecord in $panicRecords) {
        $disposition = $null
        if ($acknowledged.ContainsKey($panicRecord.Fingerprint)) {
            $disposition = $acknowledged[$panicRecord.Fingerprint]
            $knownCount++
            if ($disposition -eq 'fixed') { $regressionCount++ }
        }
        $panicRecord | Add-Member -NotePropertyName Disposition -NotePropertyValue $disposition
    }
    $hang = $false
    foreach ($name in @('panic.log.bak', 'panic.log', 'mimageviewer.log.bak', 'mimageviewer.log')) {
        $log = Join-Path $logDir $name
        if (Test-Path -LiteralPath $log) {
            if (Select-String -LiteralPath $log -Pattern 'UI THREAD HANG suspected' -SimpleMatch -Quiet -Encoding UTF8 -ErrorAction Stop) {
                $hang = $true
            }
        }
    }
    $dumps = @()
    if (Test-Path -LiteralPath $DumpDir) {
        $dumps = @(Get-ChildItem -LiteralPath $DumpDir -Filter '*.dmp' -File -Recurse -ErrorAction Stop |
            ForEach-Object { $_.FullName })
    }
    return [pscustomobject]@{
        ExitCode = $ExitCode; KilledByRunner = $KilledByRunner
        ExitRecord = $record; ExitRecordStatus = $recordStatus; ExitRecordError = $recordError
        PanicRecords = $panicRecords; PanicCount = $panicRecords.Count
        KnownPanicCount = $knownCount; RegressionPanicCount = $regressionCount
        HangDetected = $hang; HasDump = ($dumps.Count -gt 0); DumpFiles = $dumps
    }
}

function Get-ComboVerdict {
    [CmdletBinding()]
    param([Parameter(Mandatory = $true)]$Facts)
    $reasons = @()
    if ($Facts.KnownPanicCount -gt 0) { $reasons += "known panic records: $($Facts.KnownPanicCount)" }
    if ($Facts.RegressionPanicCount -gt 0) { $reasons += "regression (fixed panic): $($Facts.RegressionPanicCount)" }
    $recordValid = $Facts.ExitRecordStatus -ceq 'Valid' -and (Test-ComboExitRecord $Facts.ExitRecord)
    if ($recordValid) {
        $kind = if ($null -eq $Facts.ExitRecord.finished_kind) { 'null' } else { $Facts.ExitRecord.finished_kind }
        $reasons += "shutdown path=$($Facts.ExitRecord.path); script finished_kind=$kind"
    }

    # First matching row wins. Diagnostic failures cannot be overwritten by
    # missing evidence, an environment exit, or an apparently successful script.
    if ($Facts.HasDump -or (-not $Facts.KilledByRunner -and $Facts.ExitCode -notin @(0, 1, 2))) {
        $verdict = 'Crash'
        if ($Facts.HasDump) { $reasons += 'WER dump present' }
        if (-not $Facts.KilledByRunner -and $Facts.ExitCode -notin @(0, 1, 2)) {
            $reasons += "abnormal process exit: $($Facts.ExitCode)"
        }
    } elseif ($Facts.PanicCount -gt 0 -or $Facts.HangDetected -or $Facts.KilledByRunner -or $Facts.ExitCode -eq 1) {
        $verdict = 'Failure'
        if ($Facts.PanicCount -gt 0) { $reasons += "new panic records: $($Facts.PanicCount)" }
        if ($Facts.HangDetected) { $reasons += 'UI THREAD HANG suspected' }
        if ($Facts.KilledByRunner) { $reasons += 'runner timeout kill' }
        if ($Facts.ExitCode -eq 1) { $reasons += 'script exit 1' }
    } elseif ($recordValid -and $Facts.ExitRecord.path -ceq 'forced-watchdog') {
        $verdict = 'ShutdownHang'
        $reasons += 'forced-watchdog terminated shutdown'
    } elseif ($Facts.ExitCode -eq 2 -or -not $recordValid -or $Facts.ExitRecord.path -ceq 'run-native-error') {
        $verdict = 'Environment'
        if ($Facts.ExitCode -eq 2) { $reasons += 'environment exit 2' }
        if ($recordValid -and $Facts.ExitRecord.path -ceq 'run-native-error') { $reasons += 'run_native returned an error' }
        if (-not $recordValid) { $reasons += "exit record missing or invalid: $($Facts.ExitRecordStatus); $($Facts.ExitRecordError)" }
    } elseif ($Facts.ExitCode -eq 0 -and $Facts.ExitRecord.finished_kind -ceq 'Success' -and
        $Facts.ExitRecord.path -ceq 'run-native-return' -and $Facts.ExitRecord.exit_code -eq $Facts.ExitCode) {
        $verdict = 'Success'
        $reasons += 'script success, exit 0, and normal shutdown evidence'
    } else {
        $verdict = 'Environment'
        $reasons += 'incomplete or inconsistent success evidence'
    }
    return [pscustomobject]@{ Verdict = $verdict; Reasons = @($reasons); ExitCode = $Facts.ExitCode }
}
