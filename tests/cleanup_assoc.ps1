# File-based test: does Remove-Item delete HKCU assoc keys? (used by UnregisterAssoc)
$ErrorActionPreference = 'Continue'
foreach ($k in @('HKCU:\Software\Classes\.nova','HKCU:\Software\Classes\NovaFile')) {
  try { Remove-Item -Path $k -Recurse -Force -ErrorAction SilentlyContinue; Write-Output ("OK removed: $k") }
  catch { Write-Output ("ERR: $k : " + $_.Exception.Message) }
}
Start-Sleep -Seconds 1
foreach ($k in @('.nova','NovaFile')) {
  $v = [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\Classes\' + $key='', '', $null)
}
foreach ($k in @('.nova','NovaFile')) {
  $p = 'HKEY_CURRENT_USER\Software\Classes\' + $k
  $k2 = [Microsoft.Win32.Registry]::OpenSubKey('HKEY_CURRENT_USER\Software\Classes\' + $k)
  if ($k2) { Write-Output ("STILL EXISTS: " + $k); $k2.Close() } else { Write-Output ("gone: " + $k) }
}