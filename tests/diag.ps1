$ErrorActionPreference = 'Continue'
$root = (Get-Location).Path
$t = Join-Path $env:TEMP "nova_inst_test"
$setup = Join-Path $root 'dist\Nova-Setup-x64.exe'

function Clean-Assoc {
  foreach ($k in @('HKCU\Software\Classes\.nova','HKCU\Software\Classes\NovaFile')) {
    try { [Microsoft.Win32.Registry]::DeleteKey($k,$true) } catch {}
  }
}
function Get-PathVal { return [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Environment','Path',$null) }
function In-Path($dir) { $p = Get-PathVal; return ($null -ne $p -and ($p -split ';' -contains $dir)) }

Write-Output "=== clean ==="
Remove-Item -Recurse -Force $t -ErrorAction SilentlyContinue
Clean-Assoc

Write-Output "=== install ==="
& $setup /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR="$t" | Out-Null
Write-Output "install exit: $LASTEXITCODE"
Write-Output "--- nova_debug.txt ---"; Get-Content "$env:TEMP\nova_debug.txt" -ErrorAction SilentlyContinue
Write-Output "PATH contains dir after install: $(In-Path $t)"
Write-Output ".nova after install: " + [Microsoft.Win32.Registry]::GetValue('HKCU\Software\Classes\.nova','','')

Write-Output "=== uninstall ==="
& "$t\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART | Out-Null
Start-Sleep -Seconds 2
Write-Output "install dir exists after uninstall: $(Test-Path $t)"
Write-Output ".nova after uninstall: " + [Microsoft.Win32.Registry]::GetValue('HKCU\Software\Classes\.nova','','')
Write-Output "NovaFile after uninstall: " + [Microsoft.Win32.Registry]::GetValue('HKCU\Software\Classes\NovaFile','','')
Write-Output "PATH contains dir after uninstall: $(In-Path $t)"