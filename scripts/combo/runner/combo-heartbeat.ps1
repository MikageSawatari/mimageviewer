# Live evidence and independent guest deadline guard. No product launch or input.
[CmdletBinding()]
param([Parameter(Mandatory = $true)][DateTimeOffset]$GuestDeadlineUtc)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\scripts\combo\Nightly.ps1')
Assert-ComboGuestBoundary -ScriptPath $PSCommandPath -ScriptName 'combo-heartbeat.ps1'
$out = 'C:\Users\WDAGUtilityAccount\Desktop\out'
$ErrorActionPreference = 'SilentlyContinue'
$tick = 0
while (-not (Test-Path -LiteralPath (Join-Path $out 'done.txt'))) {
    if (Test-ComboHeartbeatShutdown -NowUtc ([DateTimeOffset]::UtcNow) -GuestDeadlineUtc $GuestDeadlineUtc -Done (Test-Path -LiteralPath (Join-Path $out 'done.txt'))) {
        Add-Content -LiteralPath (Join-Path $out 'heartbeat.txt') -Encoding UTF8 -Value ("{0:o} GUEST DEADLINE SHUTDOWN: no done.txt at GuestDeadlineUtc; guest_deadline={1:o}" -f [DateTimeOffset]::UtcNow, $GuestDeadlineUtc)
        & shutdown.exe /s /t 0 /f | Out-Null
        Add-Content -LiteralPath (Join-Path $out 'heartbeat.txt') -Encoding UTF8 -Value "shutdown request returned exit=$LASTEXITCODE; no retry"
        break
    }
    $processes = @(Get-Process -Name mimageviewer -ErrorAction SilentlyContinue | ForEach-Object {
        "pid={0} responding={1} cpu={2:N1} ws={3}MB" -f $_.Id, $_.Responding, $_.CPU, [int]($_.WorkingSet64 / 1MB)
    })
    Add-Content -LiteralPath (Join-Path $out 'heartbeat.txt') -Encoding UTF8 -Value ("{0:o} {1}" -f [DateTimeOffset]::UtcNow, ($processes -join ' | '))
    if ($tick % 5 -eq 0 -and (Test-Path -LiteralPath (Join-Path $out 'active-trial.json'))) {
        $active = Get-Content -LiteralPath (Join-Path $out 'active-trial.json') -Encoding UTF8 -Raw | ConvertFrom-Json
        # The runner is the only writer, and all paths are guest disposable paths.
        if ($active.data -like 'C:\combo-run\trials\*\data' -and $active.name -match '^\d{3}-multi-window-stills$') {
            $live = Join-Path $out ("live\" + $active.name)
            & robocopy.exe $active.data (Join-Path $live 'data') '*.log' '*.jsonl' '*.txt' '*.bak' /S /R:0 /W:0 /NFL /NDL /NJH /NJS /NP | Out-Null
            & robocopy.exe $active.evidence (Join-Path $live 'evidence') /E /R:0 /W:0 /NFL /NDL /NJH /NJS /NP | Out-Null
        }
    }
    $tick++
    Start-Sleep -Seconds 2
}
