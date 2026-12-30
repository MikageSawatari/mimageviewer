# Times of the Opus cache on the sub-PC. ASCII only. Sounds are never played.
param([string]$Out = "$PSScriptRoot\..\results")
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$log = "$Out\opus-times.txt"; $exe = "$PSScriptRoot\opuscheck.exe"
"cpu: $((Get-CimInstance Win32_Processor).Name), load before: $((Get-CimInstance Win32_Processor).LoadPercentage)%, $(Get-Date -Format s)" | Out-File -Encoding utf8 $log
foreach ($round in 1..3) {
    foreach ($p in 'vocals', 'rest', 'drums', 'bass', 'other') { "encode $p round ${round}: $(& $exe encode "$PSScriptRoot\$p.f32" "$Out\$p.opk")" | Out-File -Encoding utf8 -Append $log }
    "A round ${round}: $(& $exe bench "$Out\vocals.opk" "$Out\rest.opk")" | Out-File -Encoding utf8 -Append $log
    "B round ${round}: $(& $exe bench "$Out\vocals.opk" "$Out\drums.opk" "$Out\bass.opk" "$Out\other.opk")" | Out-File -Encoding utf8 -Append $log
}
$w = [Diagnostics.Stopwatch]::StartNew()
$jobs = foreach ($p in 'vocals', 'drums', 'bass', 'other') { Start-Process $exe -ArgumentList 'encode', "`"$PSScriptRoot\$p.f32`"", "`"$Out\$p-together.opk`"" -NoNewWindow -PassThru -RedirectStandardOutput "$Out\$p.txt" }
$jobs | Wait-Process
"B, four encoders at once, wall seconds: $([math]::Round($w.Elapsed.TotalSeconds, 2))" | Out-File -Encoding utf8 -Append $log
Remove-Item "$Out\*.opk", "$Out\vocals.txt", "$Out\drums.txt", "$Out\bass.txt", "$Out\other.txt"
Get-Content $log
