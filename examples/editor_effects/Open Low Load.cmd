@echo off
setlocal
cd /d "%~dp0"
set "KIMO_HWACCEL=off"
set "KIMO_THREADS=1"
set "RAYON_NUM_THREADS=1"
set "OMP_NUM_THREADS=1"
set "KIMO_MEM_MB=350"
start "Kimo Edit Pack" /belownormal /affinity 40 "%~dp0kimo-gui.exe"
endlocal
