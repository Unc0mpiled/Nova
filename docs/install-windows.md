# Installing Nova on Windows

The Windows x64 setup executable is named `Nova-Setup.exe`. Run it to choose an
installation directory. The default is `%LOCALAPPDATA%\Programs\Nova` and the
installer runs with per-user privileges. Setup adds the installation directory
to the user PATH so `nova.exe` is available from new terminals.

Open a new PowerShell window after setup. Existing terminals may retain their
previous environment. Check the installation with the following commands.

```powershell
nova --version
nova doctor
nova compile .\hello.nova
.\hello.exe
```

Use `nova compile .\hello.nova --release` for an optimized executable. Nova
also accepts `build` in place of `compile`. Use Windows Settings > Apps to
uninstall Nova. If the command is unavailable, check the selected install
directory and the user PATH, then open a new terminal.

Update availability depends on the release source configured for the installed
build. `nova update --check` reports whether that build can check for updates.
No published release or successful update is implied by these instructions.

## Building the installer

On a Windows release machine, install the Rust Windows x64 MSVC target, Visual
Studio C++ build tools, Windows SDK and Inno Setup. From the repository root run
`./packaging/build-installer.ps1`. The script stages the compiler toolchain
alongside the Nova executables and writes `dist/Nova-Setup.exe` by default.
Review third-party redistribution terms before distributing the bundled libraries.
Installer, upgrade and uninstall behavior still require testing on a clean
Windows installation before publication.
