#requires -version 5
# Battery Hub kurulumu. Smart App Control imzali EXE'lere izin veriyor ama
# imzali NSIS setup'ini da engelledigi icin kurulum bu script ile yapiliyor.
param([switch]$AllowUnsigned)
$ErrorActionPreference = 'Stop'
$here   = Split-Path -Parent $MyInvocation.MyCommand.Path
$app    = 'Battery Hub'
# Program and data apart: the program goes where per-user programs belong,
# the app keeps its data (devices.json, sounds, images, diagnostics.log) in
# %LOCALAPPDATA%\Battery Hub as before, so a reinstall never touches it.
$target = Join-Path $env:LOCALAPPDATA "Programs\$app"
$data   = Join-Path $env:LOCALAPPDATA $app
$exe    = Join-Path $target 'battery-hub.exe'

Write-Host "Battery Hub -> $target" -ForegroundColor Cyan

# Which files are run or copied, and whose signature each must carry: Self =
# the same certificate as this script, Microsoft = Microsoft Corporation, Any =
# any valid one. A .cmd carries no signature, so Kaldir.cmd is only copied.
$files = [ordered]@{ 'battery-hub.exe' = 'Self'; 'WebView2Loader.dll' = 'Microsoft'; 'uninstall.ps1' = 'Self'; 'Kaldir.cmd' = $null }
$me = $MyInvocation.MyCommand.Path
$self = $null
if (-not $AllowUnsigned) { $self = Get-AuthenticodeSignature -LiteralPath $me }
# -AllowUnsigned (Kur.cmd /yerel) is for a build the user made themselves.
function Assert-Signed($file, $maker) {
    if ($AllowUnsigned -or -not $maker) { return }
    $sig = Get-AuthenticodeSignature -LiteralPath $file
    $subject = $sig.SignerCertificate.Subject
    $why = $null
    if ($sig.Status -ne 'Valid') { $why = "imza durumu: $($sig.Status)" }
    elseif ($maker -eq 'Microsoft' -and $subject -notmatch '^([^"]*, )?O=Microsoft Corporation(,|$)') { $why = "baska biri imzalamis: $subject" }
    elseif ($maker -eq 'Self' -and $sig.SignerCertificate.Thumbprint -ne $self.SignerCertificate.Thumbprint) { $why = "kurulum scriptinden baska biri imzalamis: $subject" }
    if ($why) {
        throw ("Imza kabul edilmedi: $file`r`n  $why`r`n" +
            "  Dosya degistirilmis olabilir ya da yerel bir derleme olabilir.`r`n" +
            "  Indirdiyseniz paketi resmi surum sayfasindan yeniden indirin.`r`n" +
            '  Kendi derlemenizse sunu calistirin: Kur.cmd /yerel')
    }
}

# Everything is checked before the running app is stopped; the copies that get
# installed are staged next to their place under a name that keeps the
# extension, checked, and only then moved over the old files (each old file
# stays beside its place as .old until all are in). On any failure the old
# files are put back first, then what is true is said; the app is started again
# only if it was running and the old installation is whole.
$staged = @{}
$undo = @()
$running = @()
$runPaths = @()
$madeTarget = -not (Test-Path -LiteralPath $target)
try {
    Assert-Signed $me 'Any'
    foreach ($name in $files.Keys) {
        if (-not (Test-Path -LiteralPath (Join-Path $here $name))) { throw "Dosya bulunamadi: $(Join-Path $here $name)" }
    }
    foreach ($name in $files.Keys) { Assert-Signed (Join-Path $here $name) $files[$name] }
    New-Item -ItemType Directory -Path $target -Force | Out-Null
    # A .old left by an interrupted run is the installed file when that is gone.
    foreach ($name in $files.Keys) {
        $dest = Join-Path $target $name
        if (-not (Test-Path -LiteralPath $dest) -and (Test-Path -LiteralPath "$dest.old")) { Move-Item -LiteralPath "$dest.old" -Destination $dest -Force }
    }
    foreach ($name in $files.Keys) {
        $stage = Join-Path $target ([IO.Path]::GetFileNameWithoutExtension($name) + '.new' + [IO.Path]::GetExtension($name))
        $staged[$name] = $stage
        Copy-Item -LiteralPath (Join-Path $here $name) -Destination $stage -Force
        Assert-Signed $stage $files[$name]
    }
    $running = @(Get-Process battery-hub -ErrorAction SilentlyContinue)
    $runPaths = @($running | ForEach-Object { $_.Path } | Where-Object { $_ } | Sort-Object -Unique)
    if ($running) { $running | Stop-Process -Force; Start-Sleep -Milliseconds 800 }
    foreach ($name in $files.Keys) {
        $dest = Join-Path $target $name
        $backup = $null
        if (Test-Path -LiteralPath $dest) {
            $backup = "$dest.old"
            Move-Item -LiteralPath $dest -Destination $backup -Force
        }
        $undo += , @($dest, $backup)
        Move-Item -LiteralPath $staged[$name] -Destination $dest -Force
    }
} catch {
    $problem = $_.Exception.Message
    $failed = @()
    for ($i = $undo.Count - 1; $i -ge 0; $i--) {
        $dest, $backup = $undo[$i]
        try {
            if (Test-Path -LiteralPath $dest) { Remove-Item -LiteralPath $dest -Force }
            if ($backup) { Move-Item -LiteralPath $backup -Destination $dest -Force }
        } catch { $failed += $(if ($backup) { $backup } else { $dest }) }
    }
    foreach ($stage in $staged.Values) { Remove-Item -LiteralPath $stage -Force -ErrorAction SilentlyContinue }
    if ($failed) {
        Write-Host "Kurulum yarim kaldi, kurulum eksik: $problem" -ForegroundColor Red
        Write-Host "Geri konamayan dosya: $($failed -join ', ')" -ForegroundColor Red
        Write-Host 'Uygulama kapali kalsin; scripti yeniden calistirin.' -ForegroundColor Red
        exit 1
    }
    Write-Host "Kurulum yapilamadi, onceki kurulum oldugu gibi birakildi:`r`n$problem" -ForegroundColor Red
    if ($madeTarget -and -not (Get-ChildItem -LiteralPath $target -Force -ErrorAction SilentlyContinue)) {
        Remove-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue
    }
    foreach ($path in $runPaths) { if (Test-Path -LiteralPath $path) { Start-Process -FilePath $path } }
    exit 1
}
# No .old stays after a successful swap, also none from an earlier run.
foreach ($name in $files.Keys) { Remove-Item -LiteralPath (Join-Path $target "$name.old") -Force -ErrorAction SilentlyContinue }

# Up to 0.3.x this script put the program into the data folder; take the
# program files out of it and leave the data where it is. Only once the new
# files are in place.
foreach ($old in 'battery-hub.exe', 'onceki-battery-hub.exe', 'WebView2Loader.dll', 'Kaldir.cmd', 'uninstall.ps1') {
    Remove-Item -LiteralPath (Join-Path $data $old) -Force -ErrorAction SilentlyContinue
}

# The shortcut and the Add/Remove Programs entry.
try {
    $shell = New-Object -ComObject WScript.Shell
    $lnk = $shell.CreateShortcut((Join-Path $shell.SpecialFolders('Programs') "$app.lnk"))
    $lnk.TargetPath = $exe
    $lnk.WorkingDirectory = $target
    $lnk.IconLocation = "$exe,0"
    $lnk.Save()

    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Battery Hub'
    New-Item -Path $key -Force | Out-Null
    Set-ItemProperty $key DisplayName     $app
    $version = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    if ($version) { $version = $version.Trim([char]0).Trim() }
    if (-not $version) { $version = '0.0.0' }
    Set-ItemProperty $key DisplayVersion $version
    Set-ItemProperty $key Publisher       'Axthrowa'
    Set-ItemProperty $key DisplayIcon     $exe
    Set-ItemProperty $key InstallLocation $target
    # Settings starts this string as is; the installed uninstall.ps1 of a local
    # build is unsigned, so it needs the same /yerel.
    $uninstall = '"{0}"' -f (Join-Path $target 'Kaldir.cmd')
    if ($AllowUnsigned) { $uninstall += ' /yerel' }
    Set-ItemProperty $key UninstallString $uninstall
    Set-ItemProperty $key NoModify 1 -Type DWord
    Set-ItemProperty $key NoRepair 1 -Type DWord
} catch {
    Write-Host "Program kuruldu ama kisayol ya da kayit olusturulamadi: $($_.Exception.Message)" -ForegroundColor Red
    Write-Host "Battery Hub simdi kapali. Program burada: $exe" -ForegroundColor Red
    Write-Host 'Scripti yeniden calistirin.' -ForegroundColor Red
    exit 1
}

# Windows kabuk ikon onbellegini tazele
# Without it an old icon stays for a while, so a failure here is not reported.
try {
    Add-Type -Namespace Shell32 -Name Api -MemberDefinition @'
[DllImport("shell32.dll")] public static extern void SHChangeNotify(int e, uint f, IntPtr a, IntPtr b);
'@
    [Shell32.Api]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
} catch { }

$sig = (Get-AuthenticodeSignature -LiteralPath $exe).Status
Write-Host "Kuruldu. Imza: $sig" -ForegroundColor Green
Write-Host "Baslat menusunde 'Battery Hub' olarak gorunur." -ForegroundColor Green

if ((Read-Host 'Simdi baslatilsin mi? (E/h)') -notmatch '^[hH]') {
    Start-Process -FilePath $exe
    Write-Host 'Tepside calisiyor.' -ForegroundColor Green
}
