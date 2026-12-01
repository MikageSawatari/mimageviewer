# Shared read-only panic parsing. Dot-sourcing only defines functions.
function ConvertFrom-FileTimeIntervals {
    param([string]$Intervals)
    # The log stores SystemTime as 100ns intervals since 1601-01-01 UTC.
    $value = [double]$Intervals
    $unix = $value / 1e7 - 11644473600
    return [DateTimeOffset]::FromUnixTimeSeconds([long]$unix).LocalDateTime
}

function Get-PanicFingerprint {
    param([string]$Location, [string]$Payload)
    # Ids, addresses and counts differ between occurrences of the same defect.
    $normalized = [regex]::Replace($Payload, '\d+', '#')
    return "$Location`t$normalized"
}

function Read-PanicRecords {
    param([string]$Dir)
    $records = @()
    # The writer rotates panic.log to panic.log.bak at 4 MiB, so read the
    # older generation first to keep the list chronological.
    foreach ($name in @('panic.log.bak', 'panic.log')) {
        $path = Join-Path $Dir $name
        if (-not (Test-Path -LiteralPath $path)) { continue }
        foreach ($line in [System.IO.File]::ReadLines($path)) {
            $m = [regex]::Match(
                $line,
                '^\[SystemTime \{ intervals: (?<iv>\d+) \}\] PANIC at (?<loc>\S+): (?<msg>.*)$')
            if (-not $m.Success) { continue }
            $records += [pscustomobject]@{
                When        = ConvertFrom-FileTimeIntervals $m.Groups['iv'].Value
                Location    = $m.Groups['loc'].Value
                Payload     = $m.Groups['msg'].Value
                Fingerprint = Get-PanicFingerprint $m.Groups['loc'].Value $m.Groups['msg'].Value
                Source      = $name
            }
        }
    }
    return $records
}

function Read-Acknowledged {
    param([string]$Path)
    $ack = @{}
    if (-not (Test-Path -LiteralPath $Path)) { return $ack }
    foreach ($line in [System.IO.File]::ReadLines($Path)) {
        if ($line.Trim().Length -eq 0) { continue }
        if ($line.StartsWith('#')) { continue }
        $parts = $line -split "`t"
        if ($parts.Count -lt 3) { continue }
        # location <TAB> normalized-payload <TAB> disposition [<TAB> note]
        $ack["$($parts[0])`t$($parts[1])"] = $parts[2]
    }
    return $ack
}

