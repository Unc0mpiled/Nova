# End-to-end verification for the Nova installer (silent install/upgrade/uninstall).
# Usage: powershell -File tests\installer_verify.ps1
$ErrorActionPreference = 'Continue'
$root = (Get-Location).Path
$setup = Join-Path $root 'dist\Nova-Setup-x64.exe'
$t = Join-Path $env:TEMP "nova_inst_test"
$desktop = [Environment]::GetFolderPath('Desktop')
$log = Join-Path $env:TEMP "nova_install.log"
$fail = 0
function Check($name, $cond) {
  if ($cond) { Write-Output ("  PASS: " + $name) } else { Write-Output ("  FAIL: " + $name); $script:fail++ }
}
function Clean-Path($dir) {
  $p = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null)
  if ($null -ne $p) {
    $parts = $p -split ';' | Where-Object { $_ -ne '' -and $_.TrimEnd('\') -ne $dir.TrimEnd('\') }
    if ($parts.Count -gt 0) { [Microsoft.Win32.Registry]::SetValue('HKEY_CURRENT_USER\Environment','Path',($parts -join ';'),[Microsoft.Win32.RegistryValueKind]::ExpandString) }
    else { [Microsoft.Win32.Registry]::DeleteValue('HKEY_CURRENT_USER\Environment','Path') }
  }
}
function Clean-Assoc {
  foreach ($k in @('HKEY_CURRENT_USER\Software\Classes\.nova','HKEY_CURRENT_USER\Software\Classes\NovaFile','HKEY_CURRENT_USER\Software\Classes\NovaSourceFile.8F3B2A61-5C7D-4E29-9A1B-6D0C4E8F2A33','HKEY_CURRENT_USER\Software\Nova\Installer')) {
    try { Remove-Item -Path $k -Recurse -Force -ErrorAction SilentlyContinue } catch {}
  }
}
function Uninstall {
  $u = Join-Path $t 'unins000.exe'
  if (Test-Path $u) { & $u /VERYSILENT /SUPPRESSMSGBOXES /NORESTART | Out-Null }
}

Write-Output "=== 1. Clean slate ==="
Remove-Item -Recurse -Force $t -ErrorAction SilentlyContinue
Remove-Item "$desktop\Nova.lnk" -Force -ErrorAction SilentlyContinue
Remove-Item "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova" -Recurse -Force -ErrorAction SilentlyContinue
Clean-Path $t
Clean-Assoc
Check "PATH clean (no install dir)" (-not ([Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null) -split ';' -contains $t))

Write-Output "=== 2. Silent install ==="
& $setup /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="$log" /DIR="$t" | Out-Null
Check "install exit 0" ($LASTEXITCODE -eq 0)
Check "nova.exe installed" (Test-Path "$t\nova.exe")
Check "nova-updater.exe installed" (Test-Path "$t\nova-updater.exe")
Check "version reports 0.1.0" ((& "$t\nova.exe" --version 2>&1) -match '0\.1\.0')

Write-Output "=== 3. PATH ==="
$path = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null)
Check "PATH contains install dir" ($null -ne $path -and ($path -split ';' -contains $t))
Check "PATH has single entry (no dup)" (($path -split ';' | Where-Object { $_ -eq $t }).Count -eq 1)

Write-Output "=== 4. File association (unique Nova ProgID) ==="
$prog = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\Classes\.nova','', $null)
Check ".nova points to a Nova ProgID" ($prog -and $prog -notmatch '^\s*$' -and $prog -ne 'NovaFile')
$cmd = [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\Software\Classes\$prog\shell\open\command",'', $null)
Check "open command points to nova.exe" ($cmd -like "*$t\nova.exe*%1*")

Write-Output "=== 5. Shortcuts ==="
Check "Start Menu Nova.lnk" (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova\Nova.lnk")
Check "Start Menu Uninstall.lnk" (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova\Uninstall Nova.lnk")
Check "desktop shortcut absent by default" (-not (Test-Path "$desktop\Nova.lnk"))

Write-Output "=== 6. Run via 'nova' from PATH (fresh child, arbitrary cwd) ==="
$childScript = "$env:TEMP\child_test.ps1"
$childContent = @'
$env:PATH = [Environment]::GetEnvironmentVariable('Path','User') + ';' + $env:PATH
Set-Location C:\Windows
nova --version
nova "$env:TEMP\hello_test.nova"
'@
[IO.File]::WriteAllText($childScript, $childContent, (New-Object System.Text.UTF8Encoding($false)))
Check "nova on PATH resolves" ((& powershell -NoProfile -File $childScript 2>&1) -match '0\.1\.0')
Check "runs .nova from arbitrary cwd" ((& powershell -NoProfile -File $childScript 2>&1) -match 'ran from arbitrary cwd')

Write-Output "=== 7. doctor from install ==="
Check "doctor shows install dir" ((& "$t\nova.exe" doctor 2>&1) -match [regex]::Escape($t))

Write-Output "=== 8. Idempotent reinstall (no duplicate PATH) ==="
& $setup /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="$t" | Out-Null
$path2 = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null)
Check "PATH still single entry after reinstall" (($path2 -split ';' | Where-Object { $_ -eq $t }).Count -eq 1)
Check "reinstall exit 0" ($LASTEXITCODE -eq 0)

Write-Output "=== 9. Desktop shortcut + uninstall cleans up ==="
# Create a desktop shortcut with the same target the installer uses, then
# verify the uninstaller removes it (mirrors the desktop option being enabled).
$ws = New-Object -ComObject WScript.Shell
$desktop = [Environment]::GetFolderPath('Desktop')
$l = $ws.CreateShortcut("$desktop\Nova.lnk")
$l.TargetPath = "$t\nova.exe"
$l.WorkingDirectory = $t
$l.Save()
Check "desktop shortcut created" (Test-Path "$desktop\Nova.lnk")
Uninstall
Start-Sleep -Seconds 1
Check "install dir removed" (-not (Test-Path $t))
$path3 = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null)
Check "PATH entry removed on uninstall" ($null -eq $path3 -or ($path3 -split ';' -notcontains $t))
Check ".nova association removed" ($null -eq [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\Classes\.nova','', $null))
Check "NovaFile key removed" ($null -eq [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\Classes\NovaFile','', $null))
Check "Start Menu shortcut removed" (-not (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nova\Nova.lnk"))
Check "desktop shortcut removed on uninstall" (-not (Test-Path "$desktop\Nova.lnk"))

Write-Output ""
if ($fail -eq 0) { Write-Output "ALL CHECKS PASSED" } else { Write-Output "$fail CHECK(S) FAILED" }
exit $fail