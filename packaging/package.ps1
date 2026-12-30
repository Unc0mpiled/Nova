<#
.SYNOPSIS
    Builds and packages a Nova release for Windows x64.

.DESCRIPTION
    Produces, in dist/:
      - Nova-<version>-x64.zip          (contents at the archive root; the
                                        updater extracts this and expects
                                        nova.exe / nova-updater.exe at the root)
      - manifest.json                   (release manifest, signed when a signing
                                        key is provided)
      - SHA256SUMS                      (sha256 of the zip and manifest)

    The package contains the release binaries plus LICENSE/README. The private
    signing key is never included; when NOVA_SIGNING_KEY (or --sign-key-env) is
    set, manifest.json is signed in place with target/release/nova-sign.

.PARAMETER Version
    Release version (defaults to the Cargo package version).

.PARAMETER Channel
    Update channel name (default: stable).

.PARAMETER OutputDir
    Directory for artifacts (default: dist).

.PARAMETER PackageUrl
    Public URL the manifest will point the package at. If omitted, a placeholder
    is written and the manifest must be rewritten/relocated by the deploy step.

.PARAMETER SignKeyEnv
    Environment variable holding the hex Ed25519 secret key used to sign the
    manifest. If unset, the manifest is left unsigned (dev builds).

.EXAMPLE
    .\packaging\package.ps1 -Version 0.2.0 -PackageUrl https://example.com/nova.zip

.EXAMPLE
    $env:NOVA_SIGNING_KEY = "<hex secret>"
    .\packaging\package.ps1 -Version 0.2.0 -SignKeyEnv NOVA_SIGNING_KEY
#>
[CmdletBinding()]
param(
    [string]$Version,
    [string]$Channel = "stable",
    [string]$OutputDir = "dist",
    [string]$PackageUrl = "",
    [string]$SignKeyEnv = "NOVA_SIGNING_KEY",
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
$stamp = (Get-Date).ToString("yyyy-MM-dd")
$dist = Join-Path $root $OutputDir
New-Item -ItemType Directory -Force -Path $dist | Out-Null

Write-Host "==> Building release $Version ($platform)"
if (-not $SkipBuild) {
    $env:NOVA_VERSION = $Version
    # Static CRT so the shipped binaries are self-contained (no VC++ redist
    # dependency) and updates don't drag runtime DLLs along.
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    cargo build --release --bin nova --bin nova-updater --bin nova-sign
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

$sha = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLower()

$hasKey = [Environment]::GetEnvironmentVariable($SignKeyEnv)
$placeholderUrl = ($null -eq $PackageUrl) -or ($PackageUrl -like '*OFFICIAL_RELEASE_URL*')

if ($Channel -eq 'stable') {
    if ($placeholderUrl) {
        throw "Stable release requires a real -PackageUrl; refusing to use a placeholder URL."
    }
    if (-not $hasKey) {
        throw "Stable release requires a signing key ($SignKeyEnv); refusing to publish an unsigned stable manifest."
    }
}
elseif ($placeholderUrl) {
    Write-Warning "Dev release with placeholder PackageUrl (acceptable for dev only)."
}
elseif (-not $hasKey) {
    Write-Warning "Dev release without a signing key (manifest left UNSIGNED; acceptable for dev only)."
}

Write-Host "==> Writing manifest.json"
$manifest = [ordered]@{
    product                   = "Nova"
    version                   = $Version
    channel                   = $Channel
    platform                  = $platform
    minimum_updater_version   = "0.1.0"
    release_date              = $stamp
    release_notes             = "Nova $Version"
    package_url               = if ($PackageUrl) { $PackageUrl } else { "https://OFFICIAL_RELEASE_URL/Nova-$Version-$platform.zip" }
    package_sha256            = $sha
    min_windows               = "10.0"
    signature                 = ""
}
$manifestPath = Join-Path $dist "manifest.json"
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$json = $manifest | ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText($manifestPath, $json, $utf8NoBom)

if (Test-Path (Join-Path $root "target\release\nova-sign.exe")) {
    if ($hasKey) {
        Write-Host "==> Signing manifest with $SignKeyEnv"
        # Pass the key via an environment variable (--key-env), not as a command-line argument,
        # so it is not exposed in the process list or logs.
        & (Join-Path $root "target\release\nova-sign.exe") $manifestPath --key-env $SignKeyEnv
        if ($LASTEXITCODE -ne 0) { throw "nova-sign failed" }
    }
    else {
        Write-Warning "No signing key ($SignKeyEnv not set); manifest left UNSIGNED (dev build)."
    }
} else {
    Write-Warning "nova-sign.exe not found; manifest left UNSIGNED."
}

$sums = Join-Path $dist "SHA256SUMS"
$sumText = (@(
    "$sha  $(Split-Path $zip -Leaf)",
    "$((Get-FileHash -Algorithm SHA256 -Path $manifestPath).Hash.ToLower())  $(Split-Path $manifestPath -Leaf)"
) -join "`r`n") + "`r`n"
[System.IO.File]::WriteAllText($sums, $sumText, $utf8NoBom)

Write-Host ""
Write-Host "==> Release artifacts in $dist"
Get-ChildItem $dist | Select-Object Name, Length | Format-Table -AutoSize
Write-Host "Package SHA-256: $sha"
Write-Host "Next: upload $zip and $manifestPath to your release endpoint, then point"
Write-Host "NOVA_UPDATE_MANIFEST_URL / NOVA_UPDATE_PUBKEY at this build."
