$ErrorActionPreference = 'Continue'
$root = (Get-Location).Path
$t = Join-Path $env:TEMP "nova_inst_test"
$setup = "$env:TEMP\Nova-Setup-x64.exe"

function PathHas($d) { $p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null); return ($null -ne $p -and ($p -split ';' -contains $d)) }
function KeyExists($k) { return (Test-Path "Registry::HKEY_CURRENT_USER\Software\Classes\$k") }

Get-Process nova,unins000 -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force $t -ErrorAction SilentlyContinue
Remove-Item "$env:LOCALAPPDATA\nova_dbg.txt","$env:LOCALAPPDATA\nova_uninstall_dbg.txt" -ErrorAction SilentlyContinue
Get-ChildItem $env:TEMP -Filter "is-*" -Directory -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
foreach ($k in @('.nova','NovaFile')) { try { Remove-Item -Path "HKCU:\Software\Classes\$k" -Recurse -Force -ErrorAction SilentlyContinue } catch {} }
$p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null)
if ($null -ne $p) { $parts = $p -split ';' | Where-Object { $_ -ne '' -and $_.TrimEnd('\') -ne $t.TrimEnd('\') }; if ($parts.Count -gt 0) { [Microsoft.Win32.Registry]::SetValue('HKEY_CURRENT_USER\Environment','Path',($parts -join ';'),[Microsoft.Win32.RegistryValueKind]::ExpandString) } else { [Microsoft.Win32.Registry]::DeleteValue('HKEY_CURRENT_USER\Environment','Path') } }

Write-Output "########## INSTALL ##########"
& $setup /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="$t" | Out-Null
Write-Output "install exit: $LASTEXITCODE"
Write-Output "=== nova_dbg.txt FULL ==="; Get-Content "$env:LOCALAPPDATA\nova_dbg.txt" -ErrorAction SilentlyContinue
Write-Output "PATH has dir after install: $(PathHas $t)"
Write-Output "assoc .nova exists after install: $(KeyExists '.nova')"

Write-Output "########## UNINSTALL ##########"
& "$t\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART | Out-Null
Start-Sleep -Seconds 2
Write-Output "=== nova_uninstall_dbg.txt FULL ==="; Get-Content "$env:LOCALAPPDATA\nova_uninstall_dbg.txt" -ErrorAction SilentlyContinue
Write-Output "after uninstall: assoc .nova exists: $(KeyExists '.nova') ; NovaFile exists: $(KeyExists 'NovaFile') ; install dir exists: $(Test-Path $t) ; Start Menu lnk: $(Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova\Nova.lnk") ; PATH has dir: $(PathHas $t)"