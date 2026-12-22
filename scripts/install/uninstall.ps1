#requires -version 5
$ErrorActionPreference = 'SilentlyContinue'
$app    = 'Battery Hub'
$key    = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Battery Hub'
# Where install.ps1 put the program (0.4.0: Programs\Battery Hub; earlier:
# the data folder itself).
$target = (Get-ItemProperty $key).InstallLocation
if (-not $target) { $target = Join-Path $env:LOCALAPPDATA "Programs\$app" }
$data   = Join-Path $env:LOCALAPPDATA $app
$store  = Join-Path $env:APPDATA 'com.axthrowa.battery-hub'

Get-Process battery-hub | Stop-Process -Force
Start-Sleep -Milliseconds 800

Remove-Item (Join-Path $target 'battery-hub.exe') -Force
Remove-Item (Join-Path $target 'onceki-battery-hub.exe') -Force
Remove-Item (Join-Path $target 'WebView2Loader.dll') -Force
Remove-Item (Join-Path $target 'Kaldir.cmd') -Force
Remove-Item (Join-Path $target 'uninstall.ps1') -Force
Remove-Item (Join-Path $data 'diagnostics.log') -Force
$shell = New-Object -ComObject WScript.Shell
Remove-Item (Join-Path $shell.SpecialFolders('Programs') "$app.lnk") -Force
Remove-Item $key -Recurse -Force
Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name $app -Force

# The settings, the taught devices, the pictures and the sounds are the user's
# work, not the program's. Ask; do not assume.
Write-Host ''
Write-Host 'Ayarlar, eklenen cihazlar, kart gorselleri ve bildirim sesleri de silinsin mi?' -ForegroundColor Cyan
Write-Host 'Hayir derseniz yeniden kurdugunuzda hepsi yerinde olur.' -ForegroundColor DarkGray
$answer = Read-Host 'Silinsin mi? (E/H)'
if ($answer -match '^[EeYy]') {
    Remove-Item $data -Recurse -Force
    Remove-Item $store -Recurse -Force
    Write-Host 'Kullanici verileri de silindi.' -ForegroundColor Yellow
} else {
    Write-Host "Veriler birakildi: $data" -ForegroundColor Yellow
    Write-Host "                   $store" -ForegroundColor Yellow
}

# Directory.Delete refuses a folder that still holds something; Remove-Item
# would ask, and a yes would take everything in it.
foreach ($dir in $target, $data) { try { [IO.Directory]::Delete($dir) } catch { } }
Write-Host 'Kaldirildi.' -ForegroundColor Green
