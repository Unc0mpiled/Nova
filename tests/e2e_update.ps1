# End-to-end updater test using a local HTTP server and a throwaway Ed25519 key.
# Does not use production credentials or publish anything.
$ErrorActionPreference = 'Continue'
$root = (Get-Location).Path
$work = Join-Path $env:TEMP "nova_e2e"
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $work | Out-Null

$secretHex = -join (1..32 | ForEach-Object { '07' })       # test key seed 7
$wrongHex  = -join (1..32 | ForEach-Object { '08' })        # test key seed 8
$pubHex    = 'ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c'
$sign      = Join-Path $root 'target\debug\nova-sign.exe'
$oldNova   = "$env:TEMP\nova_old.exe"
$newNova   = "$env:TEMP\nova_new.exe"
$oldUpd    = "$env:TEMP\nova_updater_old.exe"
$newUpd    = "$env:TEMP\nova_updater_new.exe"

$fail = 0
function Check($name, $cond) {
  if ($cond) { Write-Output "  PASS: $name" } else { Write-Output "  FAIL: $name"; $script:fail++ }
}

function New-Package($version, $novaExe, $updExe, $outZip) {
  $stage = Join-Path $work "pkg-$version"
  Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force -Path $stage | Out-Null
  Copy-Item $novaExe (Join-Path $stage 'nova.exe')
  Copy-Item $updExe  (Join-Path $stage 'nova-updater.exe')
  Copy-Item (Join-Path $root 'LICENSE') $stage
  Copy-Item (Join-Path $root 'README.md') $stage -ErrorAction SilentlyContinue
  Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $outZip -Force
}

function New-Manifest($version, $zipPath, $sha, $secretHex, $channel='stable', $notes='test release', $sigOverride=$null) {
  $m = [ordered]@{
    product = 'Nova'; version = $version; channel = $channel; platform = 'windows-x64'
    minimum_updater_version = '0.1.0'; release_date = '2026-12-21'
    release_notes = $notes; package_url = "http://127.0.0.1:8765/$(Split-Path $zipPath -Leaf)"
    package_sha256 = $sha; min_windows = $null; signature = ''
  }
  $mp = Join-Path $work 'manifest.json'
  [System.IO.File]::WriteAllText($mp, ($m | ConvertTo-Json -Depth 4), (New-Object System.Text.UTF8Encoding($false)))
  if ($null -ne $sigOverride) {
    # unsigned / custom signature: write directly
    $m.signature = $sigOverride
    [System.IO.File]::WriteAllText($mp, ($m | ConvertTo-Json -Depth 4), (New-Object System.Text.UTF8Encoding($false)))
  } else {
    $env:TEST_SIGNING_KEY = $secretHex
    & $sign $mp --key-env TEST_SIGNING_KEY | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "nova-sign failed for $version" }
  }
  return $mp
}

function Set-Env($manifestUrl) {
  # New-Manifest writes the (re)generated manifest to the HTTP server root.
  $env:NOVA_UPDATE_MANIFEST_URL = 'http://127.0.0.1:8765/manifest.json'
  $env:NOVA_UPDATE_PUBKEY = $pubHex
  $env:NOVA_UPDATE_INSTALL_DIR = $inst
}

# --- local HTTP server -------------------------------------------------------
$server = Start-Process py -ArgumentList '-m','http.server','8765','--directory',$work -PassThru
Start-Sleep -Seconds 2

# --- package + manifest for 0.1.1 -------------------------------------------
New-Package '0.1.1' $newNova $newUpd (Join-Path $work 'Nova-0.1.1-windows-x64.zip')
$sha11 = (Get-FileHash (Join-Path $work 'Nova-0.1.1-windows-x64.zip') -Algorithm SHA256).Hash.ToLower()
$manifest11 = New-Manifest '0.1.1' (Join-Path $work 'Nova-0.1.1-windows-x64.zip') $sha11 $secretHex

# --- installed "old" Nova (0.1.0) with user data ----------------------------
$inst = Join-Path $work 'install'
New-Item -ItemType Directory -Force -Path $inst | Out-Null
Copy-Item $oldNova (Join-Path $inst 'nova.exe')
Copy-Item $oldUpd  (Join-Path $inst 'nova-updater.exe')
Set-Content -Path (Join-Path $inst 'keep.txt') -Value 'user data'
New-Item -ItemType Directory -Force -Path (Join-Path $inst 'proj') | Out-Null
Set-Content -Path (Join-Path $inst 'proj\hello.nova') -Value 'stop'

Write-Output "=== E2E: detect and apply 0.1.0 -> 0.1.1 ==="
Set-Env $manifest11
$check = & "$inst\nova.exe" update --check 2>&1 | Out-String
Write-Output $check.Trim()
Check "check detects 0.1.1" ($check -match '0\.1\.1')

Write-Output "--- confirmation gate: answer n should cancel ---"
$cancelOut = ('n' | & "$inst\nova.exe" update 2>&1 | Out-String)
Write-Output $cancelOut.Trim()
Check "prompt cancels on n" ($cancelOut -match 'cancelled')
$beforeApply = (& "$inst\nova.exe" --version 2>&1 | Out-String)
Check "still 0.1.0 after cancel" ($beforeApply -match '0\.1\.0')

Write-Output "--- applying with --yes from the running/locked install ---"
$out = (& "$inst\nova.exe" update --yes 2>&1 | Out-String)
Write-Output $out.Trim()
$ver = ''
for ($i = 0; $i -lt 60; $i++) {
  Start-Sleep -Milliseconds 500
  $ver = (& "$inst\nova.exe" --version 2>&1 | Out-String)
  if ($ver -match '0\.1\.1') { break }
}
Check "updated to 0.1.1 (locked exe swapped)" ($ver -match '0\.1\.1')
Check "user file preserved" ((Test-Path (Join-Path $inst 'keep.txt')) -and ((Get-Content (Join-Path $inst 'keep.txt')) -eq 'user data'))
Check "project preserved" (Test-Path (Join-Path $inst 'proj\hello.nova'))

Write-Output "=== NEGATIVE: bad manifest signature ==="
$badSig = New-Manifest '0.1.2' (Join-Path $work 'Nova-0.1.1-windows-x64.zip') $sha11 $wrongHex
Set-Env $badSig
$badOut = & "$inst\nova.exe" update --check 2>&1 | Out-String
Check "rejects bad signature" ($badOut -match 'failed|invalid|signature' -or $LASTEXITCODE -ne 0)

Write-Output "=== NEGATIVE: wrong package hash (rollback) ==="
$badHash = New-Manifest '0.1.2' (Join-Path $work 'Nova-0.1.1-windows-x64.zip') ('0' * 64) $secretHex
Set-Env $badHash
$before = (& "$inst\nova.exe" --version 2>&1 | Out-String)
$hashOut = & "$inst\nova.exe" update --yes 2>&1 | Out-String
Start-Sleep -Seconds 2
$after = (& "$inst\nova.exe" --version 2>&1 | Out-String)
Check "hash mismatch rejected" ($hashOut -match 'fail|mismatch|hash' -or $LASTEXITCODE -ne 0)
Check "still at pre-attempt version after rejected update" ($after -match '0\.1\.1')

Write-Output "=== NEGATIVE: downgrade (0.0.9) ==="
$pkg09 = Join-Path $work 'Nova-0.0.9-windows-x64.zip'
New-Package '0.0.9' $oldNova $oldUpd $pkg09
$sha09 = (Get-FileHash $pkg09 -Algorithm SHA256).Hash.ToLower()
$man09 = New-Manifest '0.0.9' $pkg09 $sha09 $secretHex
Set-Env $man09
$dg = & "$inst\nova.exe" update --check 2>&1 | Out-String
Check "no downgrade offered" ($dg -match 'up to date|0\.1\.1')

Write-Output "=== NEGATIVE: dev channel on stable client ==="
$pkgDev = Join-Path $work 'Nova-0.1.3-windows-x64.zip'
New-Package '0.1.3' $newNova $newUpd $pkgDev
$shaDev = (Get-FileHash $pkgDev -Algorithm SHA256).Hash.ToLower()
$manDev = New-Manifest '0.1.3' $pkgDev $shaDev $secretHex 'dev'
Set-Env $manDev
$dc = & "$inst\nova.exe" update --check 2>&1 | Out-String
Check "dev channel not applied to stable" ($dc -match 'up to date')

Write-Output "=== NEGATIVE: unsigned manifest ==="
$unsigned = New-Manifest '0.1.4' (Join-Path $work 'Nova-0.1.1-windows-x64.zip') $sha11 $secretHex '' 'unsigned' ''
Set-Env $unsigned
$uc = & "$inst\nova.exe" update --check 2>&1 | Out-String
Check "rejects unsigned manifest" ($uc -match 'failed|invalid|signature' -or $LASTEXITCODE -ne 0)

Write-Output "=== NEGATIVE: archive path traversal ==="
$travZip = Join-Path $work 'Nova-trav-windows-x64.zip'
py -c "import zipfile,sys; z=zipfile.ZipFile(sys.argv[1],'w'); z.writestr('../evil.txt','pwned'); z.close()" $travZip
$travSha = (Get-FileHash $travZip -Algorithm SHA256).Hash.ToLower()
$travMan = New-Manifest '0.1.4' $travZip $travSha $secretHex
Set-Env $travMan
$travOut = & "$inst\nova.exe" update --yes 2>&1 | Out-String
Start-Sleep -Seconds 1
$travVer = (& "$inst\nova.exe" --version 2>&1 | Out-String)
Check "rejects path traversal" ($travOut -match 'fail|unsafe|unsafe zip|path' -or $LASTEXITCODE -ne 0)
Check "version unchanged after traversal rejection" ($travVer -match '0\.1\.1')

Write-Output "=== NEGATIVE: excessive archive entries (zip bomb guard) ==="
$bombZip = Join-Path $work 'Nova-bomb-windows-x64.zip'
py -c "import zipfile,sys; z=zipfile.ZipFile(sys.argv[1],'w'); [z.writestr(f'f{i}','') for i in range(2500)]; z.close()" $bombZip
$bombSha = (Get-FileHash $bombZip -Algorithm SHA256).Hash.ToLower()
$bombMan = New-Manifest '0.1.5' $bombZip $bombSha $secretHex
Set-Env $bombMan
$bombOut = & "$inst\nova.exe" update --yes 2>&1 | Out-String
Start-Sleep -Seconds 1
$bombVer = (& "$inst\nova.exe" --version 2>&1 | Out-String)
Check "rejects excessive entry count" ($bombOut -match 'fail|too many|entries' -or $LASTEXITCODE -ne 0)
Check "version unchanged after bomb rejection" ($bombVer -match '0\.1\.1')

Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue
Write-Output ""
if ($fail -eq 0) { Write-Output "E2E: ALL CHECKS PASSED" } else { Write-Output "E2E: $fail CHECK(S) FAILED" }
exit $fail