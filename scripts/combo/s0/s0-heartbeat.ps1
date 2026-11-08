# S0 heartbeat inside Windows Sandbox. ASCII only.
# Started hidden by s0-logon.ps1. Every 2 seconds it appends one line to
# Desktop\out\heartbeat.txt (mapped to the host), so that if the Sandbox
# itself dies the host still knows the last moment it was alive and what
# mIV was doing then. Every 10 seconds it copies mIV's small log files of
# each case to Desktop\out\live\<case>, because the Sandbox disk is lost
# when the Sandbox closes. Stops when done.txt appears or after 45 minutes.
$ErrorActionPreference = 'SilentlyContinue'
$out = Join-Path $env:USERPROFILE 'Desktop\out'
$hb = Join-Path $out 'heartbeat.txt'
$runRoot = 'C:\combo-run'
$deadline = (Get-Date).AddMinutes(45)
$tick = 0
while ((Get-Date) -lt $deadline -and -not (Test-Path -LiteralPath (Join-Path $out 'done.txt'))) {
    $procs = @(Get-Process -Name mimageviewer -ErrorAction SilentlyContinue | ForEach-Object {
        "pid={0} responding={1} cpu={2:N1} ws={3}MB" -f $_.Id, $_.Responding, $_.CPU, [int]($_.WorkingSet64 / 1MB)
    })
    $runner = @(Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" | Where-Object { $_.CommandLine -like '*s0-runner.ps1*' }).Count
    $state = if ($procs.Count -gt 0) { $procs -join ' | ' } else { 'no mimageviewer' }
    Add-Content -LiteralPath $hb -Value ("{0}  runner={1} {2}" -f (Get-Date -Format 'HH:mm:ss.fff'), $runner, $state) -Encoding UTF8
    if ($tick % 5 -eq 0) {
        Get-ChildItem -LiteralPath $runRoot -Directory | ForEach-Object {
            $data = Join-Path $_.FullName 'data'
            if (Test-Path -LiteralPath $data) {
                & robocopy.exe $data (Join-Path $out ("live\" + $_.Name)) '*.log' '*.jsonl' '*.txt' '*.bak' /S /R:0 /W:0 /NFL /NDL /NJH /NJS /NP | Out-Null
            }
        }
    }
    $tick++
    Start-Sleep -Seconds 2
}
Add-Content -LiteralPath $hb -Value ("{0}  heartbeat stop" -f (Get-Date -Format 'HH:mm:ss.fff')) -Encoding UTF8
