[CmdletBinding()]
param([Parameter(Mandatory)][string]$Destination)

$ErrorActionPreference = "Stop"
$sysroot = (& rustc --print sysroot).Trim()
if ($LASTEXITCODE -ne 0) { throw "Cannot locate the Rust compiler sysroot." }
$target = "x86_64-pc-windows-msvc"
$targetLib = Join-Path $sysroot "lib\rustlib\$target\lib"
$linker = Join-Path $sysroot "lib\rustlib\$target\bin\rust-lld.exe"
if (!(Test-Path $targetLib) -or !(Test-Path $linker)) {
    throw "The Windows x64 MSVC Rust target and rust-lld are required to package Nova."
}

$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
if (!(Test-Path $vswhere)) { throw "Visual Studio C++ build tools are required on the release machine." }
$vs = (& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath).Trim()
if (!$vs) { throw "Cannot locate the MSVC x64 libraries." }
$msvc = Get-ChildItem (Join-Path $vs "VC\Tools\MSVC") -Directory | Sort-Object Name -Descending | Select-Object -First 1
$vcLib = Join-Path $msvc.FullName "lib\x64"
$sdkRoot = (Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots").KitsRoot10
$sdk = Get-ChildItem (Join-Path $sdkRoot "Lib") -Directory |
    Where-Object { (Test-Path (Join-Path $_.FullName "um\x64\kernel32.lib")) -and (Test-Path (Join-Path $_.FullName "ucrt\x64\libucrt.lib")) } |
    Sort-Object Name -Descending | Select-Object -First 1
if (!$sdk) { throw "Cannot locate Windows SDK x64 libraries." }

$bin = Join-Path $Destination "bin"
$rustLib = Join-Path $Destination "lib\rustlib\$target"
$nativeLib = Join-Path $Destination "native-libs"
New-Item -ItemType Directory -Force -Path $bin, (Join-Path $rustLib "bin"), $nativeLib | Out-Null
Copy-Item (Join-Path $sysroot "bin\rustc.exe") $bin
Get-ChildItem (Join-Path $sysroot "bin") -Filter "rustc_driver*.dll" | Copy-Item -Destination $bin
Copy-Item $targetLib (Join-Path $rustLib "lib") -Recurse
Copy-Item $linker (Join-Path $rustLib "bin")
foreach ($name in @("libcmt.lib", "libvcruntime.lib", "oldnames.lib", "legacy_stdio_definitions.lib")) {
    $file = Join-Path $vcLib $name
    if (Test-Path $file) { Copy-Item $file $nativeLib }
}
foreach ($name in @("kernel32.lib", "user32.lib", "ntdll.lib", "userenv.lib", "ws2_32.lib", "dbghelp.lib", "synchronization.lib", "advapi32.lib", "bcrypt.lib", "crypt32.lib")) {
    $file = Join-Path $sdk.FullName "um\x64\$name"
    if (Test-Path $file) { Copy-Item $file $nativeLib }
}
Copy-Item (Join-Path $sdk.FullName "ucrt\x64\libucrt.lib") $nativeLib
$licenses = Join-Path $sysroot "share\doc\rust\licenses"
if (Test-Path $licenses) { Copy-Item $licenses (Join-Path $Destination "rust-licenses") -Recurse }
foreach ($name in @("COPYRIGHT.html", "COPYRIGHT-library.html")) {
    $file = Join-Path $sysroot "share\doc\rust\$name"
    if (Test-Path $file) { Copy-Item $file $Destination }
}
Write-Host "Staged native compiler in $Destination"
