# Releasing Nova (Windows x64)

This document covers building, signing, packaging, and shipping Nova releases,
and how the automatic updater works.

## Prerequisites

- Rust toolchain (rust-version 1.85+; stable recommended).
- Windows for building the Windows binaries (or cross-compile from another OS;
  the workflows build on `windows-latest`).
- Inno Setup (`iscc`) only if you want to build the `installer/Nova.iss` packaged
  installer. The PowerShell installer (`installer/Install-Nova.ps1`) needs no
  extra tools.
- For signing: an Ed25519 keypair. Generate one (test/offline):
  ```powershell
  # 32-byte seed hex (also usable as the 64-byte seed||pub form via nova-sign)
  python -c "import os;print(os.urandom(32).hex())"
  ```
  Keep the **secret key private**; it is used only in the release pipeline and
  is never shipped. The corresponding **public key** (32 bytes hex) is baked
  into released binaries so they can verify manifests.

## One-time key setup

1. Generate a signing keypair. The private (secret) key signs manifests; the
   public key verifies them.
2. Store the secret key as a GitHub Actions secret `NOVA_SIGNING_KEY` (hex).
3. Store the public key as a repository variable `NOVA_UPDATE_PUBKEY` (hex) and
   the manifest URL as `NOVA_UPDATE_MANIFEST_URL`
   (e.g. `https://example.com/nova/manifest.json`).
4. Your release server must accept `PUT` (or the deploy step is adjusted) for
   `manifest.json` and the versioned zip at the paths derived from the URL.

> Until a real keypair and endpoint are configured, builds ship with placeholders
> and `nova doctor` reports the update source as NOT configured.

## Release process (automatic, via tag)

1. Merge to `main`, then push a tag:
   ```powershell
   git tag v0.2.0
   git push origin v0.2.0
   ```
2. The `Release` workflow (`.github/workflows/release.yml`):
   - runs tests on Ubuntu + Windows;
- builds release binaries, packages `Nova-<ver>-windows-x64.zip` with contents
      at the archive root, computes SHA-256, writes `manifest.json`, and signs it
      with `nova-sign` using `NOVA_SIGNING_KEY`;
   - builds the Inno Setup installer `Nova-Setup-x64.exe` (static-CRT binaries,
     per-user install, options page, optional WebView2, integrated `nova update`,
     clean uninstall) and uploads it alongside the zip/manifest;
   - bakes `NOVA_UPDATE_MANIFEST_URL` / `NOVA_UPDATE_PUBKEY` into the binaries
     via `build.rs` at build time;
   - creates a GitHub Release and uploads the zip, installer, manifest, and
     `SHA256SUMS`;
   - publishes the manifest + package to the update endpoint (re-signing after
     rewriting `package_url`).

The `Dev Builds` workflow (`.github/workflows/dev.yml`) builds and uploads
unsigned debug/release binaries on pushes to `main` and PRs (for testing only —
do not distribute these as official updates).

## Manual packaging

```powershell
# Build, zip, sha256, and (optionally) sign a manifest
$env:NOVA_SIGNING_KEY = "<hex secret>"
.\packaging\package.ps1 -Version 0.2.0 `
    -PackageUrl "https://example.com/nova/Nova-0.2.0-windows-x64.zip"
```

Outputs in `dist/`:

- `Nova-<ver>-windows-x64.zip` — `nova.exe`, `nova-updater.exe`, `LICENSE`,
  `README.md` at the archive root (the updater extracts and expects these at
  the root).
- `Nova-Setup-x64.exe` — the single-file Inno Setup installer (per-user,
  native registry/PATH/shortcuts, real LICENSE acceptance, optional WebView2,
  integrated `nova update`, clean uninstall). This is the file users download.
- `manifest.json` — signed release manifest (unsigned if no key is set).
- `SHA256SUMS` — SHA-256 of the zip, installer, and manifest.

### Manifest schema

```json
{
  "product": "Nova",
  "version": "0.2.0",
  "channel": "stable",
  "platform": "windows-x64",
  "minimum_updater_version": "0.1.0",
  "release_date": "2026-12-21",
  "release_notes": "Nova 0.2.0",
  "package_url": "https://example.com/nova/Nova-0.2.0-windows-x64.zip",
  "package_sha256": "<sha256 of the zip>",
  "min_windows": "10.0",
  "signature": "<hex ed25519 signature>"
}
```

The signature is over the canonical JSON with `signature` blanked
(`updater::canonical_manifest_bytes`). Both signer and verifier must produce the
same field order — the struct declaration order guarantees this.

## Installing / updating

### End users (automatic)

- `nova update` checks the manifest URL baked at build time, verifies the
  Ed25519 signature and the package SHA-256, downloads, stages, applies via the
  separate `nova-updater.exe` (so the running `nova.exe` is not locked), verifies
  the new build, and rolls back on failure.
- `nova update --check` / `nova update --version` report only.

### Manual / offline

```powershell
# Install or upgrade from a local package (verifies optional SHA-256)
.\installer\Install-Nova.ps1 -Package .\Nova-0.2.0-windows-x64.zip -ExpectedSha256 <hex>

# Install/upgrade from a signed remote release
.\installer\Install-Nova.ps1 -ManifestUrl <url>/manifest.json -PubKey <hex>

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
`Nova-Setup-x64.exe` to install/upgrade and `nova update` to update.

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
entry. It is a separate distribution artifact and is intentionally **not** part
of the signed `manifest.json` (the auto-updater updates the CLI zip, not the
installer).

## Updating the built-in update endpoint/key

`UpdateConfig::from_env` precedence: runtime env var `NOVA_UPDATE_MANIFEST_URL` /
`NOVA_UPDATE_PUBKEY` → value baked at build time (`build.rs`, from the same env
when compiling a release) → dev placeholders. To change the endpoint/key for an
existing build, rebuild with those env vars set, or ship a build with them baked
in. For field updates without rebuilding, the installer/CI should produce a new
build with the new values baked.

## Signing and known limitations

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
- `nova update` requires the update manifest URL/public key to be configured at
  build time (repo variables/secrets). Until then it reports NOT configured.

## Testing the updater locally

The integration suite (`tests/update_test.rs`) spins a local HTTP server, builds a
signed package with a throwaway dev keypair, and exercises check/download/
verify/apply/rollback plus signature and hash rejection. Run:

```powershell
cargo test --test update_test
```

## Troubleshooting

- **`doctor` says NOT configured** — no real manifest URL/public key baked in;
  set `NOVA_UPDATE_MANIFEST_URL` / `NOVA_UPDATE_PUBKEY` at build time or via env.
- **Signature verification failed** — the manifest was signed with a different
  key than the baked public key, or `package_url` was rewritten without
  re-signing (always re-sign after editing a manifest).
- **SHA-256 mismatch** — the package file is corrupt/tampered or the manifest
  is stale; rebuild and repackage.
- **Apply failed / rolled back** — the new `nova.exe --version` did not succeed
  (e.g. missing DLL or bad package); the backup is restored. Check the staged
  package contents.
- **`nova-updater.exe not found`** — the package must include the helper (the
  release zip does); the updater falls back to in-process apply but cannot
  replace the running `nova.exe` until restart.