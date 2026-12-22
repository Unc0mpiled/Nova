$ErrorActionPreference = 'Continue'
$root = (Get-Location).Path
$t = Join-Path $env:TEMP "nova_inst_test"
$setup = Join-Path $root 'dist\Nova-Setup-x64.exe'

# Thorough clean
Get-Process nova,unins000 -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force $t -ErrorAction SilentlyContinue
Remove-Item "$env:USERPROFILE\nova_dbg.txt","$env:USERPROFILE\nova_uninstall_dbg.txt" -ErrorAction SilentlyContinue
Get-ChildItem $env:TEMP -Filter "is-*" -Directory -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
foreach ($k in @('HKEY_CURRENT_USER\Software\Classes\.nova','HKEY_CURRENT_USER\Software\Classes\NovaFile')) { try { [Microsoft.Win32.Registry]::DeleteKey($k,$true) } catch {} }
$p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null)
if ($null -ne $p) { $parts = $p -split ';' | Where-Object { $_ -ne '' -and $_.TrimEnd('\') -ne $t.TrimEnd('\') }; if ($parts.Count -gt 0) { [Microsoft.Win32.Registry]::SetValue('HKEY_CURRENT_USER\Environment','Path',($parts -join ';'),[Microsoft.Win32.RegistryValueKind]::ExpandString) } else { [Microsoft.Win32.Registry]::DeleteValue('HKEY_CURRENT_USER\Environment','Path') } }

function PathHas($dir) { $p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null); return ($null -ne $p -and ($p -split ';' -contains $dir)) }
function AssocNova { return [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\Classes\.nova','', $null) }

Write-Output "=== INSTALL (silent) ==="
& $setup /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="$t" | Out-Null
Write-Output "install exit: $LASTEXITCODE"
Write-Output "files: $((Get-ChildItem $t -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name) -join ', ')"
Write-Output "--- nova_dbg.txt ---"; Get-Content "$env:USERPROFILE\nova_dbg.txt" -ErrorAction SilentlyContinue
Write-Output "PATH has dir after install: $(PathHas $t)"
Write-Output "assoc .nova after install: '$($(AssocNova))'"

Write-Output "=== UNINSTALL (silent) ==="
& "$t\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART | Out-Null
Start-Sleep -Seconds 2
Write-Output "--- nova_uninstall_dbg.txt ---"; Get-Content "$env:USERPROFILE\nova_uninstall_dbg.txt" -ErrorAction SilentlyContinue
Write-Output "install dir exists after uninstall: $(Test-Path $t)"
Write-Output "assoc .nova after uninstall: '$($(AssocNova))'"
Write-Output "PATH has dir after uninstall: $(PathHas $t)"
Write-Output "Start Menu Nova.lnk exists: $(Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova\Nova.lnk")"