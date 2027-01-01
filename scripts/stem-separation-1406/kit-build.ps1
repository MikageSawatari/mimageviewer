# Builds the folder that measures on another PC. -Models limits it to a few models. ASCII only.
param([string]$Kit = 'C:\home\mimageviewer-subpc\stem-1406\kit', [string[]]$Models = @(), [string]$Onnx = 'onnx')
$g = 'G:\home\miv-stem-fission'; $k = $Kit; $sp = "$g\venv\Lib\site-packages"
$q = '/NFL','/NDL','/NJH','/NJS','/NP','/R:1','/W:1'
New-Item -ItemType Directory -Force "$k\python\site-packages" | Out-Null
Copy-Item C:\Python313\python.exe, C:\Python313\python3.dll, C:\Python313\python313.dll, C:\Python313\vcruntime140.dll, C:\Python313\vcruntime140_1.dll, C:\Python313\LICENSE.txt "$k\python"
Copy-Item C:\Windows\System32\msvcp140.dll, C:\Windows\System32\msvcp140_1.dll "$k\python"
robocopy C:\Python313\DLLs "$k\python\DLLs" /E /XF _tkinter.pyd tcl*.dll tk*.dll _test*.pyd @q
robocopy C:\Python313\Lib "$k\python\Lib" /E /XD site-packages __pycache__ test idlelib tkinter ensurepip turtledemo @q
foreach ($d in (Get-ChildItem $sp -Directory | Where-Object Name -match '^(numpy|numpy\.libs|numpy-.*|onnxruntime|onnxruntime_directml-.*)$')) { robocopy $d.FullName "$k\python\site-packages\$($d.Name)" /E /XD __pycache__ tests @q }
[IO.File]::WriteAllText("$k\python\python313._pth", "Lib`r`nDLLs`r`nsite-packages`r`n")
Copy-Item "$PSScriptRoot\kit_bench.py" $k
Copy-Item "$PSScriptRoot\kit-run-all.ps1" "$k\run-all.ps1"
Copy-Item "$PSScriptRoot\kit-verify.ps1" "$k\verify.ps1"
Copy-Item "$PSScriptRoot\kit-recheck.ps1" "$k\recheck.ps1"
robocopy "$g\kit\data" "$k\data" /E @q
foreach ($d in (Get-ChildItem "$g\$Onnx" -Directory | Where-Object { $_.Name -notmatch 'tiny' -and $_.Name -ne 'small-fp32-plain-s1' -and (-not $Models -or $_.Name -in $Models) })) { robocopy $d.FullName "$k\onnx\$($d.Name)" /E @q }
# The list of hashes that verify.ps1 reads.
$lines = Get-ChildItem $k -Recurse -File | Where-Object Name -ne 'SHA256SUMS.txt' | Sort-Object FullName | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.FullName.Substring($k.Length + 1) }
[IO.File]::WriteAllText("$k\SHA256SUMS.txt", ($lines -join "`n") + "`n")
"{0} files, {1:N2} GiB" -f @($lines).Count, ((Get-ChildItem $k -Recurse -File | Measure-Object Length -Sum).Sum / 1GB)
exit 0
