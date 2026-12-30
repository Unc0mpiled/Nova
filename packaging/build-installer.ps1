<#
.SYNOPSIS
    Builds the single-file Nova-Setup-x64.exe installer with Inno Setup.

.DESCRIPTION
    Builds optimized release binaries (static CRT, no VC++ redist dependency),
    stages them with docs, then compiles installer/Nova.iss into
    dist/Nova-Setup-x64.exe. Requires Inno Setup (iscc) on PATH or INNO_ISCC env.

.PARAMETER Version
    Release version (defaults to the Cargo package version).

.PARAMETER OutputDir
    Output directory for the installer (default: dist).

.PARAMETER Iscc
    Path to iscc.exe. Auto-detected if omitted.

.PARAMETER SkipBuild
    Skip the cargo build (reuse target/release binaries already built, e.g.
    by package.ps1 which uses the static CRT).

.EXAMPLE
    .\packaging\build-installer.ps1 -Version 0.2.0
#>
[CmdletBinding()]
param(
    [string]$Version,
    [string]$OutputDir = "dist",
    [string]$Iscc,
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $Version) {
    $Version = (Select-String -Path Cargo.toml -Pattern '^version' | Select-Object -First 1).Line.Split('"')[1]
}

# Locate iscc.
if (-not $Iscc) {
    $candidates = @(
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    )
    $Iscc = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $Iscc -or -not (Test-Path $Iscc)) {
    throw "Inno Setup (iscc.exe) not found. Install it via: winget install --id JRSoftware.InnoSetup -e"
}
Write-Host "==> Using ISCC: $Iscc"

# Build static-CRT release binaries (unless reusing an existing build).
# Preserve any pre-existing RUSTFLAGS instead of clobbering it.
$oldRustFlags = $env:RUSTFLAGS
if (-not $SkipBuild) {
    Write-Host "==> Building static-CRT release binaries $Version"
    $env:NOVA_VERSION = $Version
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    if ($oldRustFlags) { $env:RUSTFLAGS = $oldRustFlags + " -C target-feature=+crt-static" }
    cargo build --release --bin nova --bin nova-updater
    if ($LASTEXITCODE -ne 0) {
        if ($oldRustFlags) { $env:RUSTFLAGS = $oldRustFlags } else { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue }
        throw "cargo build --release failed"
    }
    if ($oldRustFlags) { $env:RUSTFLAGS = $oldRustFlags } else { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue }
} else {
    Write-Host "==> Skipping build (reusing target/release)"
    foreach ($bin in @("nova.exe", "nova-updater.exe")) {
        if (-not (Test-Path (Join-Path $root "target\release\$bin"))) {
            throw "Missing target/release/$bin - run without -SkipBuild first."
        }
    }
}

# Stage the payload (what the installer embeds) in a comma-free temp dir: the
# workspace path contains a comma, which breaks Inno's /O and /D arguments.
$stage = Join-Path $env:TEMP "nova_stage_clean"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item (Join-Path $root "target\release\nova.exe") $stage
Copy-Item (Join-Path $root "target\release\nova-updater.exe") $stage
& (Join-Path $PSScriptRoot "stage-native-toolchain.ps1") -Destination (Join-Path $stage "native-toolchain")
Copy-Item (Join-Path $root "LICENSE") $stage
foreach ($required in @("nova.exe", "nova-updater.exe", "LICENSE")) {
    if (-not (Test-Path (Join-Path $stage $required))) {
        throw "Staging failed: missing $required in $stage"
    }
}
Copy-Item (Join-Path $root "README.md") $stage -ErrorAction SilentlyContinue
if (-not (Test-Path (Join-Path $stage "README.md"))) {
    Write-Warning "README.md not found; continuing without it."
}

# Compile the installer into a comma-free temp dir, then copy the result out.
$workOut = Join-Path $env:TEMP "nova_build_out"
if (Test-Path $workOut) { Remove-Item -Recurse -Force $workOut }
New-Item -ItemType Directory -Force -Path $workOut | Out-Null
Write-Host "==> Compiling installer -> $workOut\Nova-Setup.exe"
& $Iscc "/DMyAppVersion=$Version" "/DSourceDir=$stage" "/O$workOut" (Join-Path $root "installer\Nova.iss") | Out-String | Write-Host
if ($LASTEXITCODE -ne 0) { throw "iscc compilation failed" }

# Resolve the final output path (absolute or relative to the project root).
if ([IO.Path]::IsPathRooted($OutputDir)) {
    $outDir = $OutputDir
} else {
    $outDir = Join-Path $root $OutputDir
}
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$installer = Join-Path $outDir "Nova-Setup.exe"
Copy-Item (Join-Path $workOut "Nova-Setup.exe") $installer -Force

$size = (Get-Item $installer).Length
if ($size -lt 1024 * 1024) {
    throw "Installer looks too small ($size bytes); refusing to use it."
}
Write-Host ""
Write-Host "==> Built $installer ($([math]::Round($size/1KB,1)) KB)"
