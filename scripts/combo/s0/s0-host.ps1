# S0 host script for the sub PC (inside the RDP session from the main PC):
#   powershell -NoProfile -ExecutionPolicy Bypass -File \\tsclient\C\miv-sandbox\s0-kit\in\s0\s0-host.ps1 [-NoGpu]
# Copies the staged kit (build + scripts) to C:\miv-combo-s0\in, starts a
# self-running Windows Sandbox with the input mapped READ-ONLY and a separate
# writable output folder, no networking and no clipboard sharing, waits for it
# to finish, and copies the output back to \\tsclient\C\miv-sandbox\s0-kit\results.
# Sends no keyboard or mouse input on the host. ASCII only on purpose.
param([switch]$NoGpu, [int]$WaitMinutes = 30, [string]$Source = '\\tsclient\C\miv-sandbox\s0-kit')
$ErrorActionPreference = 'Continue'
$base = 'C:\miv-combo-s0'
$in = Join-Path $base 'in'
$out = Join-Path $base 'out'
Write-Host ("computer={0} user={1} source exists={2}" -f $env:COMPUTERNAME, $env:USERNAME, (Test-Path (Join-Path $Source 'in')))
if (Test-Path $out) { Remove-Item -LiteralPath $out -Recurse -Force }
New-Item -ItemType Directory -Force -Path $in, $out | Out-Null
& robocopy.exe (Join-Path $Source 'in') $in /MIR /NFL /NDL /NJH /NJS /NP | Out-Null
Write-Host ("copied kit, robocopy exit={0}" -f $LASTEXITCODE)
$gpu = if ($NoGpu) { 'Disable' } else { 'Enable' }
$wsb = Join-Path $base 's0.wsb'
@"
<Configuration>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>$in</HostFolder>
      <ReadOnly>true</ReadOnly>
    </MappedFolder>
    <MappedFolder>
      <HostFolder>$out</HostFolder>
      <ReadOnly>false</ReadOnly>
    </MappedFolder>
  </MappedFolders>
  <Networking>Disable</Networking>
  <ClipboardRedirection>Disable</ClipboardRedirection>
  <vGPU>$gpu</vGPU>
  <MemoryInMB>8192</MemoryInMB>
  <LogonCommand>
    <Command>powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\Users\WDAGUtilityAccount\Desktop\in\s0\s0-logon.ps1</Command>
  </LogonCommand>
</Configuration>
"@ | Set-Content -LiteralPath $wsb -Encoding ASCII
$started = Get-Date
Write-Host ("starting s0.wsb vGPU={0} at {1}" -f $gpu, $started.ToString('HH:mm:ss'))
Start-Process -FilePath $wsb
$done = Join-Path $out 'done.txt'
$deadline = $started.AddMinutes($WaitMinutes)
# Record when the Sandbox processes appear and disappear, so that a Sandbox that
# closes by itself is told apart from a runner that hangs inside it.
$seen = $false
$goneSince = $null
while (-not (Test-Path -LiteralPath $done)) {
    if ((Get-Date) -gt $deadline) { Write-Host ("TIMEOUT: no done.txt within {0} minutes" -f $WaitMinutes); break }
    # Only the VM's memory process: the window process stays while an error dialog is open.
    $sb = @(Get-Process -Name 'vmmemWindowsSandbox' -ErrorAction SilentlyContinue)
    if ($sb.Count -gt 0) {
        if (-not $seen) { Write-Host ("sandbox processes up at {0}: {1}" -f (Get-Date -Format 'HH:mm:ss'), (($sb | ForEach-Object Name | Sort-Object -Unique) -join ',')) }
        $seen = $true; $goneSince = $null
    } elseif ($seen) {
        if ($null -eq $goneSince) { $goneSince = Get-Date; Write-Host ("SANDBOX GONE without done.txt at {0}" -f $goneSince.ToString('HH:mm:ss')) }
        elseif (((Get-Date) - $goneSince).TotalSeconds -ge 30) { break }
    }
    Start-Sleep -Seconds 5
}
Start-Sleep -Seconds 15
$stamp = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + $gpu
$back = Join-Path (Join-Path $Source 'results') $stamp
New-Item -ItemType Directory -Force -Path $back | Out-Null
& robocopy.exe $out $back /E /NFL /NDL /NJH /NJS /NP | Out-Null
Write-Host ("copied results to {0} exists={1} elapsed={2:N0}s" -f $back, (Test-Path $back), ((Get-Date) - $started).TotalSeconds)
# Host events around the run (read only): errors and warnings from the
# Application and System logs, and the Hyper-V / container logs Windows Sandbox uses.
$events = Join-Path $back 'host-events.txt'
$filters = @(
    @{ LogName = 'Application'; Level = 1, 2, 3; StartTime = $started },
    @{ LogName = 'System'; Level = 1, 2, 3; StartTime = $started },
    # WER writes a guest kernel crash (ContainerCrashDump) as Information id 1001.
    @{ LogName = 'Application'; ProviderName = 'Windows Error Reporting'; Id = 1001; StartTime = $started }
)
foreach ($name in @('Microsoft-Windows-Hyper-V-Compute-Admin', 'Microsoft-Windows-Hyper-V-Compute-Operational', 'Microsoft-Windows-Hyper-V-Worker-Admin', 'Microsoft-Windows-Containers-Wcifs/Operational')) {
    $filters += @{ LogName = $name; StartTime = $started }
}
foreach ($f in $filters) {
    Add-Content -LiteralPath $events -Value ("===== {0}" -f $f.LogName) -Encoding UTF8
    Get-WinEvent -FilterHashtable $f -ErrorAction SilentlyContinue | Sort-Object TimeCreated |
        ForEach-Object { "{0:HH:mm:ss} {1} id={2} {3}: {4}" -f $_.TimeCreated, $_.LevelDisplayName, $_.Id, $_.ProviderName, (($_.Message | Out-String) -replace '\s+', ' ').Trim() } |
        Add-Content -LiteralPath $events -Encoding UTF8
}
Write-Host ("host events written: {0} lines" -f @(Get-Content -LiteralPath $events).Count)
Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = 'Windows Error Reporting'; Id = 1001; StartTime = $started } -ErrorAction SilentlyContinue |
    Where-Object { $_.Message -like '*ContainerCrashDump*' } |
    ForEach-Object { Write-Host ("GUEST KERNEL CRASH at {0:HH:mm:ss} (WER ContainerCrashDump)" -f $_.TimeCreated) }
foreach ($f in @('logon.txt', 'runner.txt', 'heartbeat.txt')) {
    Write-Host ("----- {0}" -f $f)
    Get-Content -LiteralPath (Join-Path $out $f) -ErrorAction SilentlyContinue
}
