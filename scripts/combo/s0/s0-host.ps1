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
while (-not (Test-Path -LiteralPath $done)) {
    if ((Get-Date) -gt $deadline) { Write-Host ("TIMEOUT: no done.txt within {0} minutes" -f $WaitMinutes); break }
    Start-Sleep -Seconds 5
}
Start-Sleep -Seconds 15
$stamp = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + $gpu
$back = Join-Path (Join-Path $Source 'results') $stamp
New-Item -ItemType Directory -Force -Path $back | Out-Null
& robocopy.exe $out $back /E /NFL /NDL /NJH /NJS /NP | Out-Null
Write-Host ("copied results to {0} exists={1} elapsed={2:N0}s" -f $back, (Test-Path $back), ((Get-Date) - $started).TotalSeconds)
foreach ($f in @('logon.txt', 'runner.txt')) {
    Write-Host ("----- {0}" -f $f)
    Get-Content -LiteralPath (Join-Path $out $f) -ErrorAction SilentlyContinue
}
