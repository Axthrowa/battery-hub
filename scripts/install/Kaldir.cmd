@echo off
setlocal DisableDelayedExpansion
set "ERRORLEVEL="
rem Kaldir.cmd [/yerel]  Runs uninstall.ps1 only when it carries a valid signature.
rem /yerel is for a build you made yourself: it skips the signature check.
rem uninstall.ps1 deletes this file while it runs, so the call, the pause and the
rem exit stay on one line: cmd cannot read another line of a deleted file.
set "BH_DIR=%~dp0"
set "BH_PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
set "RC=0"
if not exist "%~dp0uninstall.ps1" set "BH_MISSING=%~dp0uninstall.ps1" & goto missing
if "%~1"=="" goto signed
if /i "%~1"=="/yerel" if "%~2"=="" goto local
echo Kullanim: Kaldir.cmd [/yerel]
set "RC=2"
goto done

:local
"%BH_PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0uninstall.ps1" & pause & exit /b

:signed
"%BH_PS%" -NoProfile -Command "$f = Join-Path $env:BH_DIR 'uninstall.ps1'; $s = (Get-AuthenticodeSignature -LiteralPath $f).Status; if ($s -ne 'Valid') { Write-Host ('Imza gecerli degil: ' + $f + ' - durum: ' + $s) -ForegroundColor Red; exit 1 }"
if not "%errorlevel%"=="0" goto bad
echo Windows bu yayincinin scriptini ilk kez goruyorsa calistirip calistirmayacagini sorar; varsayilan cevap hayirdir. Yayinciya guveniyorsaniz bir kez calistir secenegini secin.
"%BH_PS%" -NoProfile -ExecutionPolicy AllSigned -File "%~dp0uninstall.ps1" & pause & exit /b

:bad
echo Dosya degistirilmis olabilir ya da yerel bir derleme olabilir.
echo Indirdiyseniz paketi resmi surum sayfasindan yeniden indirin.
echo Kendi derlemenizse sunu calistirin: Kaldir.cmd /yerel
set "RC=1"
goto done

:missing
echo Dosya bulunamadi: "%BH_MISSING%"
set "RC=1"

:done
pause
exit /b %RC%
