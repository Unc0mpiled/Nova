$ErrorActionPreference = 'Continue'
$root = (Get-Location).Path
$t = Join-Path $env:TEMP "nova_inst_test"
$setup = "$env:TEMP\Nova-Setup-x64.exe"  # fresh comma-free build
if (-not (Test-Path $setup)) { $setup = Join-Path $root 'dist\Nova-Setup-x64.exe' }

Get-Process nova,unins000 -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force $t -ErrorAction SilentlyContinue
Remove-Item "$t\nova_dbg.txt" -ErrorAction SilentlyContinue
Get-ChildItem $env:TEMP -Filter "is-*" -Directory -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
foreach ($k in @('HKEY_CURRENT_USER\Software\Classes\.nova','HKEY_CURRENT_USER\Software\Classes\NovaFile')) { try { [Microsoft.Win32.Registry]::DeleteKey($k,$true) } catch {} }
$p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null)
if ($null -ne $p) { $parts = $p -split ';' | Where-Object { $_ -ne '' -and $_.TrimEnd('\') -ne $t.TrimEnd('\') }; if ($parts.Count -gt 0) { [Microsoft.Win32.Registry]::SetValue('HKEY_CURRENT_USER\Environment','Path',($parts -join ';'),[Microsoft.Win32.RegistryValueKind]::ExpandString) } else { [Microsoft.Win32.Registry]::DeleteValue('HKEY_CURRENT_USER\Environment','Path') } }

function PathHas($d) { $p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null); return ($null -ne $p -and ($p -split ';' -contains $d)) }
function DefVal($key) { $k = [Microsoft.Win32.Registry]::OpenSubKey('HKEY_CURRENT_USER\Software\Classes\' + $key); if ($k) { $v = $k.GetValue(''); $k.Close(); return $v } return $null }

Write-Output "########## INSTALL ##########"
& $setup /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="$t" /LOG="$env:TEMP\nova_i.log" | Out-Null
Write-Output "install exit: $LASTEXITCODE"
Write-Output "--- {app}\nova_dbg.txt ---"; if (Test-Path "$t\nova_dbg.txt") { Get-Content "$t\nova_dbg.txt" -TotalCount 3 } else { "(none)" }
Write-Output "PATH has dir after install: $(PathHas $t)"
Write-Output "assoc .nova after install: '$((DefVal '.nova'))'"
Write-Output "Start Menu Nova.lnk: $(Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova\Nova.lnk")"

Write-Output "########## UNINSTALL ##########"
& "$t\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="$env:TEMP\nova_u.log" | Out-Null
Write-Output "uninstall exit: $LASTEXITCODE"
Start-Sleep -Seconds 2
Write-Output "install dir exists after uninstall: $(Test-Path $t)"
Write-Output "assoc .nova after uninstall: '$((DefVal '.nova'))'"
Write-Output "NovaFile after uninstall: '$((DefVal 'NovaFile'))'"
Write-Output "PATH has dir after uninstall: $(PathHas $t)"
Write-Output "Start Menu Nova.lnk exists: $(Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova\Nova.lnk")"
Write-Output "=== install log errors ==="; Get-Content "$env:TEMP\nova_i.log" -ErrorAction SilentlyContinue | Select-String -Pattern "error|Error|exception|fatal|runtime|Failed" | Select-Object -First 8