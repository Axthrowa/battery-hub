@echo off
rem A signed script runs under AllSigned; an unsigned one (a local build) under Bypass.
powershell -NoProfile -Command "exit [int]((Get-AuthenticodeSignature -LiteralPath '%~dp0uninstall.ps1').Status -ne 'Valid')"
if %errorlevel%==0 (set "POLICY=AllSigned") else (set "POLICY=Bypass")
powershell -NoProfile -ExecutionPolicy %POLICY% -File "%~dp0uninstall.ps1"
pause
