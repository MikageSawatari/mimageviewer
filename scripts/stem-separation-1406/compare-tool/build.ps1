# Puts the listening tool together. ASCII only. Needs the research venv only for the mel filters.
param([string]$Out = 'G:\home\miv-stem-compare-4parts', [string]$Vendor = 'C:\home\mimageviewer\vendor\ffmpeg')
$ErrorActionPreference = 'Stop'
$g = 'G:\home\miv-stem-fission'; $sp = "$g\venv\Lib\site-packages"
foreach ($d in 'lib', 'decoder', 'models\kim-fp16-safe-s4', 'models\small-fp16-safe-s4') { New-Item -ItemType Directory -Force "$Out\$d" | Out-Null }
foreach ($f in 'app.pyw', 'window.py', 'jobs.py', 'player.py', 'separate.py') { Copy-Item "$PSScriptRoot\$f" $Out }
[IO.File]::WriteAllText("$Out\readme.txt", [IO.File]::ReadAllText("$PSScriptRoot\readme.txt"), (New-Object Text.UTF8Encoding $true))
[IO.File]::WriteAllText("$Out\start.cmd", "@start `"`" C:\Python313\pythonw.exe `"%~dp0app.pyw`"`r`n")
foreach ($d in (Get-ChildItem $sp -Directory | Where-Object Name -match '^(numpy|numpy\.libs|numpy-.*|onnxruntime|onnxruntime_directml-.*)$')) {
    robocopy $d.FullName "$Out\lib\$($d.Name)" /E /XD __pycache__ tests /NFL /NDL /NJH /NJS /NP /R:1 /W:1 }
# Hard links: no second copy of the models on the disk, and they stay when the first name is deleted.
foreach ($m in @('onnx', 'kim-fp16-safe-s4'), @('onnx-fixed', 'small-fp16-safe-s4')) {
    $link = "$Out\models\$($m[1])\model.onnx"
    if (-not (Test-Path $link)) { New-Item -ItemType HardLink -Path $link -Target "$g\$($m[0])\$($m[1])\model.onnx" | Out-Null } }
& "$g\venv\Scripts\python.exe" -c "import sys, numpy, torchaudio; numpy.save(sys.argv[1], torchaudio.functional.melscale_fbanks(513, 0.0, 12000.0, 128, 24000, 'slaney', 'slaney').double().numpy())" "$Out\models\mel-filters.npy"
if ($LASTEXITCODE) { exit 1 }
# The decoder, with the LGPL shared FFmpeg.
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -products * -latest -property installationPath
foreach ($n in 'avcodec-61', 'avformat-61', 'avutil-59', 'swresample-5') { Copy-Item "$Vendor\bin\$n.dll" "$Out\decoder" }
Copy-Item "$Vendor\LICENSE.txt" "$Out\decoder\FFmpeg-LICENSE.txt"
Push-Location "$Out\decoder"
cmd /c "call `"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul && cl /nologo /utf-8 /O2 /W3 /MT /D_CRT_SECURE_NO_WARNINGS /I `"$Vendor\include`" `"$PSScriptRoot\decode.c`" /Fe:decode.exe /link /LIBPATH:`"$Vendor\lib`" avcodec.lib avformat.lib avutil.lib swresample.lib"
$code = $LASTEXITCODE
Remove-Item decode.obj -ErrorAction SilentlyContinue
Pop-Location
exit $code
