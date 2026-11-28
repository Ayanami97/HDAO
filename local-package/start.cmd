@echo off
setlocal
cd /d "%~dp0"
if not exist "%APPDATA%\Daozai\settings.txt" (
  if not exist "%APPDATA%\Daozai" mkdir "%APPDATA%\Daozai"
  copy /y "%~dp0settings.default.txt" "%APPDATA%\Daozai\settings.txt" >nul
)
start "" "%~dp0daozai.exe" --mihome
