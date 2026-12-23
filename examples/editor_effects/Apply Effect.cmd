@echo off
setlocal
set "KIMO_HWACCEL=off"
set "KIMO_THREADS=1"
if "%~1"=="" (
    "%~dp0Kimo Effects.exe"
) else (
    "%~dp0Kimo Effects.exe" "%~f1"
)
pause
