# Robust build: comma-free stage/output, verify payload, copy to temp+dist.
$ErrorActionPreference = 'Continue'
$root = (Get-Location).Path
$iscc = "C:\Users\k9734\AppData\Local\Programs\Inno Setup 6\ISCC.exe"
$stage = "$root\dist\stage-0.1.0"
if (-not (Test-Path "$stage\nova.exe")) {
  $env:RUSTFLAGS = "-C target-feature=+crt-static"; $env:NOVA_VERSION = "0.1.0"
  cargo build --release --bin nova --bin nova-updater 2>&1 | Select-String -Pattern "error|Finished" | Select-Object -First 1
  Remove-Item Env:RUSTFLAGS, Env:NOVA_VERSION -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force $stage | Out-Null
  Copy-Item -Path "$root\target\release\nova.exe","$root\target\release\nova-updater.exe","$root\LICENSE","$root\README.md" -Destination $stage -Force
}
$stage2 = Join-Path $env:TEMP "nova_stage_clean"
Remove-Item $stage2 -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory -Force $stage2 | Out-Null
Copy-Item -Path "$stage\*" -Destination $stage2 -Force
$ok = $false
for ($i = 1; $i -le 3; $i++) {
  $out = Join-Path $env:TEMP "nova_build_out"
  Remove-Item $out -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory -Force $out | Out-Null
  & $iscc "/DMyAppVersion=0.1.0" "/DSourceDir=$stage2" "/O$out" "$root\installer\Nova.iss" 2>&1 | Select-String -Pattern "Error" | Select-Object -First 1
  $kb = (Get-Item "$out\Nova-Setup-x64.exe" -ErrorAction SilentlyContinue).Length / 1KB
  Write-Output "build attempt ${i}: ${kb} KB"
  if ($kb -gt 1000) { $ok = $true; break }
}
if (-not $ok) { Write-Output "BUILD FAILED"; exit 1 }
Copy-Item "$out\Nova-Setup-x64.exe" "$env:TEMP\Nova-Setup-x64.exe" -Force
Copy-Item "$out\Nova-Setup-x64.exe" "$root\dist\Nova-Setup-x64.exe" -Force
Write-Output "BUILD OK ($env:TEMP\Nova-Setup-x64.exe)"