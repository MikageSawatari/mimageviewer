# Runs the speed part of the 1.1433 trial three times. Copy this folder to a local disk
# first. It reads base.dict and names.tsv, writes only result-*.txt beside itself, and
# does not use mIV, the network or any user data. About one minute.
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name
"$env:COMPUTERNAME  $cpu  $(Get-Date -Format s)" | Out-File result-pc.txt -Encoding ascii
.\migemo-bench.exe info base.dict | Out-File result-info.txt -Encoding ascii
foreach ($i in 1..3) {
    .\migemo-bench.exe speed base.dict names.tsv | Out-File "result-regex-$i.txt" -Encoding ascii
    .\migemo-bench.exe --joined speed base.dict names.tsv | Out-File "result-joined-$i.txt" -Encoding ascii
}
Get-Content result-pc.txt, result-info.txt
Get-ChildItem result-regex-*.txt, result-joined-*.txt | ForEach-Object { $_.Name; Get-Content $_ | Select-String '^==' }
