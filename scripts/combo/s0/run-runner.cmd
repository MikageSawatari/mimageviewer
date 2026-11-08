@echo off
rem S0: started by s0-logon.ps1 through explorer.exe so that it runs without elevation.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%USERPROFILE%\Desktop\in\s0\s0-runner.ps1"
