# Nova version/update system — implementation report

Scope of this work: add a GitHub Releases API update path and version/about CLI
reporting. The legacy manifest-signing update path has been removed; updates
now go through the GitHub Releases API only.

All verification was run on Windows x64 (PowerShell 5.1 shell), Rust 1.101.0.

## 1. Files

### Created

- `src/github_release.rs` — GitHub Releases API client, release/asset
  parsing, latest-stable selection, update check, download, and SHA-256
  checksum verification.
- `tests/github_release_tests.rs` — integration tests using a local mock
  HTTP server (std `TcpListener`) that never contacts GitHub.

### Removed

- `src/bin/nova-sign.rs` — signing helper for the manifest path.
- `tests/update_test.rs` — manifest-path integration tests.
- `tests/e2e_update.ps1` — manifest-path end-to-end script.
- `src/updater.rs` manifest/signing symbols: `Manifest`,
  `canonical_manifest_bytes`, `verify_manifest`, `sign_manifest`,
  `parse_public_key`, `parse_secret_key`, `fetch_verified_manifest`,
  `download_and_stage`, `sign_manifest_file`, `UpdateConfig`,
  `saved_channel`, `set_channel`, and the manifest-based `check`.
- `src/main.rs` manifest-path code: `cfg_summary`, `perform_update`, the
  `--channel` handling in `dispatch_update`, and the `nova update`
  subcommand (dispatch arm and `dispatch_update`).

### Modified

- `build.rs` — additionally exports `NOVA_TARGET_TRIPLE` (from the cargo
  `TARGET` triple). The `NOVA_UPDATE_MANIFEST_URL` / `NOVA_UPDATE_PUBKEY`
  baking loop was removed.
- `src/version.rs` — version constants (`VERSION`, `TARGET_TRIPLE`, `PROFILE`),
  `parts()`, `compare()`, `strip_leading_v()`, `build_summary()`, plus unit
  tests.
- `src/lib.rs` — `pub mod github_release;`.
- `src/main.rs` — CLI dispatch: `--version`/`--about`/`--check-update`/
  `--update` (with `--yes`). `doctor()` no longer prints manifest/channel
  info.
- `src/updater.rs` — kept the install/rollback machinery
  (`extract_zip`, `stage_package`, `apply_and_rollback`, `apply_wait`,
  `copy_dir`, `copy_overlay`, `copy_overlay_exclude`, `verify_installation`,
  `default_install_dir`, `sha256_hex`, `verify_sha256`); removed the
  manifest/signing/config/channel symbols.
- `src/bin/nova-updater.rs` — removed the `--verify-manifest`/`--pubkey`/
  `--package-sha` mode; still provides `--apply <staged_dir|zip> --install-dir
  <dir>` and `--wait`.
- `.github/workflows/release.yml` — removed the manifest/signing env and the
  manifest publish step; the package step now only packages.
- `packaging/package.ps1` — no manifest.json/signing; produces
  `Nova-<ver>-windows-x64.zip` and `SHA256SUMS` (zip entry only).
- `README.md`, `docs/releasing.md` — updated for the GitHub path.
- `Cargo.toml`, `Cargo.lock` — version bumped 0.1.0 → 0.1.1 (so the GitHub
  release 0.1.1 is newer than the previously installed 0.1.0);
  `ed25519-dalek` dependency removed.

## 2. Features

### Version reporting

- Single source of truth is `Cargo.toml` (`version`), overridable via the
  `NOVA_VERSION` build env var. `build.rs` exports `NOVA_VERSION` and
  `NOVA_TARGET_TRIPLE`.
- `version::VERSION`, `version::TARGET_TRIPLE`, `version::PROFILE`
  ("debug"/"release" from `cfg!(debug_assertions)`).
- `version::compare(a, b)`: compares numeric major.minor.patch; a version
  containing `-` (pre-release) sorts before the plain release
  (`1.0.0-rc.1 < 1.0.0`). Note: two different pre-release labels on the same
  core compare equal (only the presence flag is considered).
- `version::strip_leading_v()` strips a leading `v` (GitHub tags are `v0.1.1`).
- `version::build_summary()` produces the one-line `Nova <version> (<profile>, <target>)`.
- CLI `--version` prints: `nova 0.1.1 (x86_64-pc-windows-msvc, release)` (debug builds print `debug`).
- `--about` prints the build summary, executable path, platform, install
  directory (`%LOCALAPPDATA%\Programs\Nova`), update source (GitHub Releases
  API, or the `NOVA_GITHUB_API_BASE` override), and latest release info
  (tag + date) or `unavailable (<error>)`.

### GitHub Releases API path (new flags)

- Base URL default: `https://api.github.com/repos/Unc0mpiled/Nova`; override
  with `NOVA_GITHUB_API_BASE`.
- `reqwest::blocking` client with a 30-second timeout and
  `User-Agent: Nova Updater`.
- `fetch_latest_release()` — `GET {base}/releases/latest`; 404 →
  "no releases found for this repository"; 403 with
  `x-ratelimit-remaining: 0` → rate-limit error; invalid JSON → parse
  error.
- `fetch_releases()` — `GET {base}/releases` (404 → empty list).
- `latest_stable(releases)` — filters out drafts and prereleases, picks the
  max by version (tags stripped of a leading `v`).
- `check_for_update(installed_version)` — `has_update` is true when the
  latest release version is greater than the installed version
  (`version::compare(...).is_gt()`).
- Asset lookup: `find_windows_x64_asset` (name ends with
  `-windows-x64.zip`) and `find_checksums_asset` (name == `SHA256SUMS`).
- `checksum_for(checksums, filename)` parses `<hex>  <name>` /
  `<hex> <name>` lines and matches the leaf name (tolerates `./` and `\`
  path prefixes).
- `download_and_verify(client, asset, checksums_text)` downloads the asset
  bytes, looks up the expected SHA-256 for `asset.name`, and verifies via
  `nova::updater::verify_sha256`.
- `perform_github_update` (in `src/main.rs`): locate the Windows x64 asset
  and `SHA256SUMS`, download + verify the zip, extract to a staging
  directory, then apply via the extracted `apply_staged_package` (delegates
  to the `nova-updater.exe` helper when the running binary owns the install
  directory, otherwise in-process apply with rollback).
- CLI:
  - `--check-update`: check only, prints installed/latest version, release
    date, release notes; on failure prints the error and exits 1.
  - `--update`: check for and offer to install the latest update;
    `--update --yes` applies without confirmation.

## 3. Dependencies

No new dependencies. Existing ones are reused: `reqwest` (blocking,
rustls-tls), `serde`/`serde_json`, `sha2`/`hex` (via `nova::updater::
sha256_hex` / `verify_sha256`), `zip` (extraction). The GitHub tests use a
std `TcpListener` mock server (no dev-dependencies added).

## 4. Tests executed + results

All on Windows x64. A single `cargo test --locked` exceeds the 15-minute
timeout (mainly `native_backend`, ~168 s, plus full dependency compilation),
so targets were run individually.

Without the `legacy-vm` feature (required-feature targets are skipped):

| Target | Command | Result |
|---|---|---|
| lib | `cargo test --locked --lib` | 29 passed, 0 failed |
| lexer_tests | `cargo test --locked --test lexer_tests` | 10 passed |
| parser_tests | `cargo test --locked --test parser_tests` | 30 passed |
| runtime_tests | `cargo test --locked --test runtime_tests` | 17 passed |
| value_tests | `cargo test --locked --test value_tests` | 3 passed |
| stdlib_tests | `cargo test --locked --test stdlib_tests` | 20 passed |
| windows_api_tests | `cargo test --locked --test windows_api_tests` | 14 passed |
| native_backend | `cargo test --locked --test native_backend` | 3 passed (~168 s) |
| github_release_tests | `cargo test --locked --test github_release_tests` | 9 passed |

With `--features legacy-vm`:

| Target | Command | Result |
|---|---|---|
| class_tests | `cargo test --locked --features legacy-vm --test class_tests` | 21 passed |
| compiler_tests | `cargo test --locked --features legacy-vm --test compiler_tests` | 4 passed |
| import_tests | `cargo test --locked --features legacy-vm --test import_tests` | 9 passed |
| memory_tests | `cargo test --locked --features legacy-vm --test memory_tests` | 10 passed |
| ui_tests | `cargo test --locked --features legacy-vm --test ui_tests` | 4 passed |
| vm_tests | `cargo test --locked --features legacy-vm --test vm_tests` | 27 passed |
| integration_tests | `cargo test --locked --features legacy-vm --test integration_tests` | 9 passed |

Totals: 219 passed, 0 failed. (Note: `integration_tests::cli_errors_include_the_source_path_and_runtime_location` had a stale assertion: it expected `line 1, column 12`, but the CLI reports runtime locations in the native `path:line:col` form (e.g. `...bad program.nova:1:12`); the assertion was updated to match and the test now passes.)

## 5. Verification commands and results

- `cargo fmt --all -- --check` → clean (exit 0).
- `cargo clippy --all-targets --locked -- -D warnings` → clean (exit 0).
- `cargo clippy --all-targets --locked --features legacy-vm -- -D warnings` → clean (exit 0).
- `cargo build --locked` → success.
- `cargo build --release --locked` → success.
- `nova --version` → `nova 0.1.1 (x86_64-pc-windows-msvc, release)` (debug build prints `debug`).
- `nova --about` → prints version summary, executable path, platform
  (windows x86_64), install directory
  (`%LOCALAPPDATA%\Programs\Nova`), update source (GitHub Releases API),
  and latest release info (v0.1.1, published
  2026-12-30T23:26:21Z).
- `nova --check-update` → `Nova update check failed: no releases found for this repository`, exit code 1 (at that time the GitHub repo had no releases).
- End-to-end GitHub path (created during this session): release v0.1.1 was
  created on `Unc0mpiled/Nova` (tag `v0.1.1`) with assets
  `Nova-0.1.1-windows-x64.zip` and `SHA256SUMS`; `nova --update --yes`
  downloaded, checksum-verified, extracted, and installed 0.1.1 into the
  install directory; afterwards the installed `nova.exe` reports
  `nova 0.1.1 (x86_64-pc-windows-msvc, release)` and `--check-update`
  reports "Nova is up to date (0.1.1)."

## 6. Known limitations / manual steps

- No known test failures (the previously stale `integration_tests` assertion was corrected to match the CLI's actual runtime-location format.)
- The GitHub repository has release v0.1.1 (tag `v0.1.1`) with the
  required assets (`Nova-0.1.1-windows-x64.zip` and `SHA256SUMS`), so
  `--check-update` / `--update` work against the live repo. For future
  releases, a tag matching the `Cargo.toml` version (the release workflow
  verifies this) with a Windows x64 zip asset (name ending
  `-windows-x64.zip`) and a `SHA256SUMS` asset with `<sha256>  <leaf
  name>` lines is needed. No GitHub authentication is required for the
  public repo API (rate limits apply).
- Version comparison does not order distinct pre-release labels
  (`1.0.0-rc.1` vs `1.0.0-rc.2` compare equal); only the presence of a
  pre-release suffix is distinguished.
- The full test suite must be run per target (see §4) because a single
  `cargo test --locked` exceeds the 15-minute command timeout.
