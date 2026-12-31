<#
.SYNOPSIS
    Builds and packages a Nova release for Windows x64.

.DESCRIPTION
    Produces, in dist/:
      - Nova-<version>-windows-x64.zip   (contents at the archive root; the
                                        updater extracts this and expects
                                        nova.exe / nova-updater.exe at the root)
      - SHA256SUMS                      (sha256 of the zip)

    The package contains the release binaries plus LICENSE/README. The zip
    and SHA256SUMS are uploaded as assets of a GitHub release; the updater
    verifies the zip against the release SHA256SUMS.

.PARAMETER Version
    Release version (defaults to the Cargo package version).

.PARAMETER OutputDir
    Directory for artifacts (default: dist).

.EXAMPLE
    .\packaging\package.ps1 -Version 0.2.0
#>
[CmdletBinding()]
param(
    [string]$Version,
    [string]$OutputDir = "dist",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $Version) {
    $Version = (Select-String -Path Cargo.toml -Pattern '^version' | Select-Object -First 1).Line.Split('"')[1]
}
if (-not $Version) { throw "Could not determine version" }

$platform = "windows-x64"
$dist = Join-Path $root $OutputDir
New-Item -ItemType Directory -Force -Path $dist | Out-Null

Write-Host "==> Building release $Version ($platform)"
if (-not $SkipBuild) {
    $env:NOVA_VERSION = $Version
    # Static CRT so the shipped binaries are self-contained (no VC++ redist
    # dependency) and updates don't drag runtime DLLs along.
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    cargo build --release --bin nova --bin nova-updater
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
}

$stage = Join-Path $dist "stage-$Version"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

Write-Host "==> Staging binaries and docs"
Copy-Item (Join-Path $root "target\release\nova.exe") $stage
Copy-Item (Join-Path $root "target\release\nova-updater.exe") $stage
& (Join-Path $PSScriptRoot "stage-native-toolchain.ps1") -Destination (Join-Path $stage "native-toolchain")
if (Test-Path (Join-Path $root "LICENSE")) { Copy-Item (Join-Path $root "LICENSE") $stage }
if (Test-Path (Join-Path $root "README.md")) { Copy-Item (Join-Path $root "README.md") $stage }

$zip = Join-Path $dist "Nova-$Version-$platform.zip"
Write-Host "==> Creating $zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
# Contents at the archive root (matches updater.extract_zip expectations).
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -Force
Remove-Item -Recurse -Force $stage

$sha = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLower()

$sums = Join-Path $dist "SHA256SUMS"
$sumText = "$sha  $(Split-Path $zip -Leaf)`r`n"
[System.IO.File]::WriteAllText($sums, $sumText, (New-Object System.Text.UTF8Encoding($false)))

Write-Host ""
Write-Host "==> Release artifacts in $dist"
Get-ChildItem $dist | Select-Object Name, Length | Format-Table -AutoSize
Write-Host "Package SHA-256: $sha"
Write-Host "Next: upload $zip and SHA256SUMS as assets of a GitHub release."
