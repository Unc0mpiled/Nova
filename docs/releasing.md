# Releasing Nova (Windows x64)

This document covers building, packaging, and shipping Nova releases, and how the automatic updater works.

## Prerequisites

- Rust toolchain (rust-version 1.85+; stable recommended).
- Windows for building the Windows binaries (or cross-compile from another OS;
  the workflows build on `windows-latest`).
- Inno Setup (`iscc`) only if you want to build the `installer/Nova.iss` packaged
  installer.

## Release process (automatic, via tag)

1. Merge to `main`, then push a tag:
   ```powershell
   git tag v0.2.0
   git push origin v0.2.0
   ```
2. The `Release` workflow (`.github/workflows/release.yml`):
   - verifies the pushed tag matches the `Cargo.toml` version;
   - runs tests on Ubuntu + Windows;
   - builds release binaries (`nova` and `nova-updater`), packages
     `Nova-<ver>-windows-x64.zip` with contents at the archive root, computes
     the zip SHA-256, and writes `SHA256SUMS` (the zip entry only);
   - builds the Inno Setup installer `Nova-Setup-x64.exe` (static-CRT binaries,
     per-user install, options page, optional WebView2, integrated `nova --update`,
     clean uninstall) and uploads it alongside the zip and `SHA256SUMS`;
   - creates a GitHub Release (stable, not a draft or prerelease) and uploads
     the zip, `SHA256SUMS`, and installer.

The automatic updater uses the GitHub Releases API for
https://github.com/Unc0mpiled/Nova (no GitHub account required). It parses the
latest stable release (drafts and prereleases ignored), finds the
`*-windows-x64.zip` asset and the `SHA256SUMS` asset, downloads them, verifies
the zip against the `SHA256SUMS` checksum, extracts the zip, stages it, and
installs with backup and rollback. The running `nova.exe` is never replaced in
place; the separate `nova-updater.exe` helper performs the swap.

The `Dev Builds` workflow (`.github/workflows/dev.yml`) builds and uploads
unsigned debug/release binaries on pushes to `main` and PRs (for testing only —
do not distribute these as official updates).

## Manual packaging

```powershell
.\packaging\package.ps1 -Version 0.2.0
```

Outputs in `dist/`:

- `Nova-<ver>-windows-x64.zip` — `nova.exe`, `nova-updater.exe`, `LICENSE`,
  `README.md` at the archive root (the updater extracts and expects these at
  the root).
- `SHA256SUMS` — SHA-256 of the zip.

Upload the zip and `SHA256SUMS` as assets of a GitHub release.

## Installing / updating

### End users (automatic)

- `nova --check-update` / `nova --update` contact the public GitHub Releases
  API for https://github.com/Unc0mpiled/Nova (no GitHub account required), parse
  the latest stable release (drafts and prereleases ignored), compare it against
  the installed version, and report or install the update.
- `nova --update --yes` applies without interactive confirmation.
- The update package is the `Nova-<version>-windows-x64.zip` release asset. It
  is verified against the release-provided `SHA256SUMS` checksum before
  extraction, staged to a temp directory, and installed with backup and rollback.
  The running `nova.exe` is never overwritten in place: the separate
  `nova-updater.exe` helper performs the swap after the current process exits.
  User configuration and data outside the install directory are preserved.

### Manual / offline

```powershell
# Install or upgrade from a local package (verifies optional SHA-256)
.\installer\Install-Nova.ps1 -Package .\Nova-0.2.0-windows-x64.zip -ExpectedSha256 <hex>

# Uninstall
.\installer\Install-Nova.ps1 -Uninstall
```

The installer applies through `nova-updater --apply`, which backs up the current
install and rolls back if the new build fails `--version` verification. Default
install directory: `%LOCALAPPDATA%\Programs\Nova` (per-user, no admin).

### Inno Setup

The installer `Nova-Setup-x64.exe` is a single native Inno Setup EXE. PATH and
file associations are edited with Inno's Pascal registry API (with a marker and
a one-time pre-Nova backup so uninstall only touches Nova-owned entries and
restores the previous association); shortcuts use COM and Windows known folders
(`{userdesktop}`/`{userprograms}`). The real `LICENSE` is shown on Inno's native
license page (Next disabled until acceptance). WebView2 is downloaded with
`curl.exe` from Microsoft's official URL and its Authenticode signature is
verified (valid + Microsoft publisher) before it is executed; the only PowerShell
usage in the installer is that one-shot signature check. The installer uses a
unique Nova ProgID (`NovaSourceFile.8F3B2A61-...`) and does not delete a
pre-existing ProgID tree it does not own. It notes that Windows 10/11 may require
Open With > Choose another app (or Settings > Default apps) because writing
`HKCU\Software\Classes` does not always change the UserChoice default.

`installer/Install-Nova.ps1` is DEPRECATED and replaced by a stub that refuses to
run (it had a circular trust problem — verifying a package with an updater
extracted from that same package — and a destructive uninstall). Use
`Nova-Setup-x64.exe` to install/upgrade and `nova --update` to update.

Build the single-file installer (static-CRT binaries, staged in a comma-free
temp dir because the workspace path contains a comma, then copied to `dist/`):

```powershell
# Build binaries + stage + compile (also usable after package.ps1)
.\packaging\build-installer.ps1 -Version 0.2.0

# Reuse the static-CRT binaries already built by package.ps1
.\packaging\build-installer.ps1 -Version 0.2.0 -SkipBuild -OutputDir dist
```

Outputs `dist\Nova-Setup-x64.exe`. Requirements: Inno Setup 6
(`winget install --id JRSoftware.InnoSetup -e`); the script auto-detects `iscc`
or uses `INNO_ISCC`. The installer installs per-user to
`%LOCALAPPDATA%\Programs\Nova`, offers PATH / `.nova` association / desktop
shortcut / WebView2 / launch options, registers the integrated updater, and its
uninstaller removes only Nova's own files, shortcuts, association, and PATH
entry. It is a separate distribution artifact.

## Known limitations

- The installer and binaries are **not** Authenticode-signed by default. Smart
  Screen/unknown-publisher warnings may appear. To sign, add a code-signing
  certificate (AZD/EV) and a `signtool sign` step in the release workflow; do
  not claim publisher verification until that is done.
- The WebView2 bootstrapper is downloaded from Microsoft's official URL and run
  silently; Inno does not perform Authenticode verification of that download.
- GUI manual testing (clicking through every page, license rejection, launch
  button, PATH/association disabled via the options page) was not performed in
  this environment; the compiled installer was tested with silent installs,
  upgrades, PATH/association/shortcut cleanup, and the updater integration
  suite. Clean-machine testing without Rust/Cargo/Python was not performed here.
- The options page carries a live summary and the built-in Ready page shows the
  install directory; a separate custom "Ready" page was not added to avoid
  page-order/layout risk that could not be visually verified here.

## Testing the update path locally

The GitHub Releases API client is covered by `tests/github_release_tests.rs`,
which spins a local mock HTTP server (canned release/checksum responses; never
contacts GitHub) and exercises release parsing, draft/prerelease filtering,
update detection, checksum verification, and download failures. Run:

```powershell
cargo test --test github_release_tests
```

## Troubleshooting

- **SHA-256 mismatch** — the package file is corrupt/tampered or the checksums
  are stale; rebuild and repackage.
- **Apply failed / rolled back** — the new `nova.exe --version` did not succeed
  (e.g. missing DLL or bad package); the backup is restored. Check the staged
  package contents.
- **`nova-updater.exe not found`** — the package must include the helper (the
  release zip does); the updater falls back to in-process apply but cannot
  replace the running `nova.exe` until restart.
