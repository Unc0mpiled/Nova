<#
.SYNOPSIS
    DEPRECATED — do not use. Use Nova-Setup-x64.exe for installation/upgrade.

.DESCRIPTION
    This script is retired. It had a circular trust problem (it extracted
    nova-updater.exe from the downloaded package and used that helper to verify
    the same package) and its uninstall deleted the entire installation directory.
    It is replaced by the native Inno Setup installer (Nova-Setup-x64.exe) and the
    built-in updater (`nova --update`).

    This stub intentionally refuses to install or uninstall so it cannot be
    mistaken for a supported installer. To install, download and run
    Nova-Setup-x64.exe. To update an existing install, run `nova --update`.
#>
param(
    [switch]$Uninstall
)

Write-Host ""
Write-Host "DEPRECATED: Install-Nova.ps1 is no longer supported." -ForegroundColor Yellow
Write-Host "It had a circular trust problem and a destructive uninstall, and has been"
Write-Host "replaced by the native Inno Setup installer and the built-in updater."
Write-Host ""
Write-Host "To install or upgrade Nova, run Nova-Setup-x64.exe (double-click)."
Write-Host "To update an existing installation, run:  nova --update"
Write-Host "To check for updates without installing:  nova --check-update"
Write-Host ""
if ($Uninstall) {
    Write-Host "To uninstall Nova, use Settings > Apps > Nova > Uninstall, or run"
    Write-Host "Nova-Setup-x64.exe again and choose Uninstall. The installed uninstaller"
    Write-Host "removes only Nova's own files, shortcuts, PATH entry, and association."
}
exit 1