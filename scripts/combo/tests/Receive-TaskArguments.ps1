# Test-only native argument round trip. Does not start any other process.
param([string]$Root, [string]$WindowStart, [string]$WindowEnd, [int]$BatchMinutes, [int]$CaseTimeoutSeconds)
[Console]::WriteLine(([ordered]@{
    root = $Root; window_start = $WindowStart; window_end = $WindowEnd
    batch_minutes = $BatchMinutes; case_timeout_seconds = $CaseTimeoutSeconds
} | ConvertTo-Json -Compress))
