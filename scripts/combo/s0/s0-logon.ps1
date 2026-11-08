# S0 LogonCommand inside Windows Sandbox (runs elevated). ASCII only.
# 1) records this process token, 2) configures WER LocalDumps for
# mimageviewer.exe with a dump folder that non-elevated processes can write,
# 3) starts the runner without elevation through the shell (explorer.exe).
$ErrorActionPreference = 'Continue'
$in = Join-Path $env:USERPROFILE 'Desktop\in'
$out = Join-Path $env:USERPROFILE 'Desktop\out'
$log = Join-Path $out 'logon.txt'
function Note([string]$m) { Add-Content -LiteralPath $log -Value ("{0}  {1}" -f (Get-Date -Format 'HH:mm:ss.fff'), $m) -Encoding UTF8 }

Note ("logon user={0} pid={1}" -f $env:USERNAME, $PID)
(whoami /groups /fo csv | ConvertFrom-Csv | Where-Object { $_.'Group Name' -like 'Mandatory Label*' } | Select-Object -ExpandProperty 'Group Name') |
    ForEach-Object { Note ("logon integrity={0}" -f $_) }

$dumps = 'C:\combo-dumps'
New-Item -ItemType Directory -Force -Path $dumps | Out-Null
& icacls.exe $dumps /grant '*S-1-5-32-545:(OI)(CI)M' | Out-Null
Note ("dump folder acl exit={0}" -f $LASTEXITCODE)
$key = 'HKLM:\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\mimageviewer.exe'
New-Item -Path $key -Force | Out-Null
New-ItemProperty -Path $key -Name DumpFolder -PropertyType ExpandString -Value $dumps -Force | Out-Null
New-ItemProperty -Path $key -Name DumpType -PropertyType DWord -Value 1 -Force | Out-Null
New-ItemProperty -Path $key -Name DumpCount -PropertyType DWord -Value 10 -Force | Out-Null
$wer = Get-ItemProperty -Path 'HKLM:\SOFTWARE\Microsoft\Windows\Windows Error Reporting' -ErrorAction SilentlyContinue
$svc = Get-Service -Name WerSvc -ErrorAction SilentlyContinue
Note ("wer key set; WER Disabled={0} WerSvc status={1} start={2}" -f $wer.Disabled, $svc.Status, $svc.StartType)

New-Item -ItemType Directory -Force -Path 'C:\combo-run' | Out-Null
$hbScript = Join-Path $in 's0\s0-heartbeat.ps1'
Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-File', $hbScript) -WindowStyle Hidden
Note 'heartbeat started'
$cmd = Join-Path $in 's0\run-runner.cmd'
Note ("starting runner through explorer: {0}" -f $cmd)
Start-Process -FilePath 'explorer.exe' -ArgumentList ('"' + $cmd + '"')
