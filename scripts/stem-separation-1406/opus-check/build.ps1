# Builds opuscheck.exe next to the LGPL shared FFmpeg that mIV ships. ASCII only.
param([string]$Out = 'G:\home\miv-stem-fission\opus-check', [string]$Vendor = 'C:\home\mimageviewer\vendor\ffmpeg')
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -products * -latest -property installationPath
foreach ($n in 'avcodec-61', 'avutil-59', 'swresample-5') { Copy-Item "$Vendor\bin\$n.dll" $Out }
Copy-Item "$Vendor\LICENSE.txt" "$Out\FFmpeg-LICENSE.txt"
Push-Location $Out
cmd /c "call `"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul && cl /nologo /utf-8 /O2 /W3 /MT /D_CRT_SECURE_NO_WARNINGS /I `"$Vendor\include`" `"$PSScriptRoot\opuscheck.c`" /Fe:opuscheck.exe /link /LIBPATH:`"$Vendor\lib`" avcodec.lib avutil.lib swresample.lib"
$code = $LASTEXITCODE
Remove-Item opuscheck.obj -ErrorAction SilentlyContinue
Pop-Location
exit $code
