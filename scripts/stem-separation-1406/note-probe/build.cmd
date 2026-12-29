@echo off
call "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul
set D=G:\home\miv-sound\external\effetune\dsp
cl /nologo /O2 /EHsc /MP2 /DPFFFT_STATIC_DEFINE=1 /DPFFFT_SIMD_DISABLE=1 /I"%D%\vendor\pffft\include\pffft" /I"%D%\vendor\pffft\src" /c "%D%\vendor\pffft\src\pffft.c" "%D%\vendor\pffft\src\pffft_common.c" || exit /b 1
set I=/nologo /O2 /EHsc /std:c++20 /DPFFFT_STATIC_DEFINE=1 /I. /Igen /I"%D%" /I"%D%\plugins\others\sfz" /I"%D%\plugins\others\sfz_note_player" /I"%D%\plugins\analyzer\note_spectrogram" /I"%D%\plugins\analyzer\tree_models" /I"%D%\include" /I"%D%\core" /I"%D%\generated\cpp" /I"%D%\bindings\generated" /I"%D%\vendor\pffft\include\pffft"
cl %I% /c /Fochorus.obj "%D%\plugins\modulation\chorus\kernel.cpp" || exit /b 1
cl %I% /c /Fofdn.obj "%D%\plugins\reverb\fdn_reverb\kernel.cpp" || exit /b 1
cl %I% probe.cpp "%D%\core\partitioned_convolver.cpp" "%D%\core\telemetry.cpp" chorus.obj fdn.obj pffft.obj pffft_common.obj gen\*.obj /Fe:note_probe.exe

