$ErrorActionPreference = 'Continue'
$root = (Get-Location).Path
$t = Join-Path $env:TEMP "nova_inst_test"
$setup = Join-Path $root 'dist\Nova-Setup-x64.exe'
$logd = Join-Path $env:LOCALAPPDATA "nova_dbg.txt"
$logu = Join-Path $env:LOCALAPPDATA "nova_uninstall_dbg.txt"

Get-Process nova,unins000 -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force $t -ErrorAction SilentlyContinue
Remove-Item $logd,$logu -ErrorAction SilentlyContinue
Get-ChildItem $env:TEMP -Filter "is-*" -Directory -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
foreach ($k in @('HKEY_CURRENT_USER\Software\Classes\.nova','HKEY_CURRENT_USER\Software\Classes\NovaFile')) { try { [Microsoft.Win32.Registry]::DeleteKey($k,$true) } catch {} }
$p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null)
if ($null -ne $p) { $parts = $p -split ';' | Where-Object { $_ -ne '' -and $_.TrimEnd('\') -ne $t.TrimEnd('\') }; if ($parts.Count -gt 0) { [Microsoft.Win32.Registry]::SetValue('HKEY_CURRENT_USER\Environment','Path',($parts -join ';'),[Microsoft.Win32.RegistryValueKind]::ExpandString) } else { [Microsoft.Win32.Registry]::DeleteValue('HKEY_CURRENT_USER\Environment','Path') } }

function PathHas($dir) { $p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null); return ($null -ne $p -and ($p -split ';' -contains $dir)) }
function AssocNova { return [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\Classes\.nova','', $null) }
function Show($f) { if (Test-Path $f) { Get-Content $f -ErrorAction SilentlyContinue } else { "(no $f)" } }

Write-Output "########## INSTALL ##########"
& $setup /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="$t" /LOG="$env:TEMP\nova_i.log" | Out-Null
Write-Output "install exit: $LASTEXITCODE"
Write-Output "files: $((Get-ChildItem $t -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name) -join ', ')"
Write-Output "--- $logd ---"; Show $logd
Write-Output "PATH has dir: $(PathHas $t)"
Write-Output "assoc .nova: '$((AssocNova))'"

Write-Output "########## UNINSTALL ##########"
& "$t\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="$env:TEMP\nova_u.log" | Out-Null
Write-Output "uninstall exit: $LASTEXITCODE"
Start-Sleep -Seconds 2
Write-Output "--- $logu ---"; Show $logu
Write-Output "install dir exists: $(Test-Path $t)"
Write-Output "assoc .nova after uninstall: '$((AssocNova))'"
Write-Output "PATH has dir after uninstall: $(PathHas $t)"
Write-Output "Start Menu Nova.lnk exists: $(Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova\Nova.lnk")"
Write-Output "=== install log errors ==="; Get-Content "$env:TEMP\nova_i.log" -ErrorAction SilentlyContinue | Select-String -Pattern "error|Error|exception|Exception|fatal|runtime|Failed" | Select-Object -First 8