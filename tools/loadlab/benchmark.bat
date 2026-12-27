@echo off
powershell.exe -NoProfile -File "%~dp0benchmark.ps1" %*
exit /b %ERRORLEVEL%
