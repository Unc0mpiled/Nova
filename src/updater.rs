//! Official update system.
//!
//! Design:
//! - A versioned JSON manifest describes a release (version, channel, platform,
//!   package URL + SHA-256, minimum updater version, notes). The manifest is
//!   signed with Ed25519; the signature covers the manifest bytes with the
//!   `signature` field blanked, so the signer and verifier share one canonical
//!   serialization (`canonical_manifest_bytes`).
//! - The updater verifies the manifest signature against a trusted public key
//!   embedded in the build/config, downloads the package, verifies its SHA-256,
//!   extracts it to a staging directory, and only then swaps it into the install
//!   directory (backing up the old install first). Any failure rolls back.
//! - No private signing key is ever embedded or shipped; the private key lives
//!   only in the release signing environment. `sign_manifest_file` is provided
//!   for the release tooling/tests and expects a private key from a secure
//!   source (env/file), never from the distribution.
//!
//! This module has no Windows-specific code and is unit/integration testable
//! against a local HTTP server with a throwaway dev keypair.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const MANIFEST_PRODUCT: &str = "Nova";

/// A release manifest. `signature` is the hex Ed25519 signature over
/// [`canonical_manifest_bytes`] (the same struct with `signature` empty).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub product: String,
    pub version: String,
    pub channel: String,
    pub platform: String,
    pub minimum_updater_version: String,
    pub release_date: String,
    #[serde(default)]
    pub release_notes: String,
    pub package_url: String,
    pub package_sha256: String,
    #[serde(default)]
    pub min_windows: Option<String>,
    #[serde(default)]
    pub signature: String,
}

/// Canonical bytes that are signed/verified: the manifest serialized compactly
/// with the `signature` field empty. Field order is the struct declaration
/// order, so both signer and verifier produce identical bytes.
pub fn canonical_manifest_bytes(manifest: &Manifest) -> Result<Vec<u8>, String> {
    let mut blank = manifest.clone();
    blank.signature = String::new();
    serde_json::to_vec(&blank).map_err(|e| format!("serialize manifest: {e}"))
}

/// Verify the manifest's Ed25519 signature against `public_key`.
pub fn verify_manifest(manifest: &Manifest, public_key: &[u8; 32]) -> Result<(), String> {
    use ed25519_dalek::VerifyingKey;
    let vk = VerifyingKey::from_bytes(public_key).map_err(|_| "invalid public key".to_string())?;
    let sig = ed25519_dalek::Signature::from_slice(
        &hex::decode(&manifest.signature).map_err(|_| "signature is not hex".to_string())?,
    )
    .map_err(|_| "invalid signature encoding".to_string())?;
    let bytes = canonical_manifest_bytes(manifest)?;
    vk.verify_strict(&bytes, &sig)
        .map(|_| ())
        .map_err(|_| "manifest signature verification failed".to_string())
}

/// Sign a manifest (mutates `manifest.signature`) with `secret_key`.
pub fn sign_manifest(manifest: &mut Manifest, secret_key: &[u8; 32]) -> Result<(), String> {
    use ed25519_dalek::Signer;
    let sk = ed25519_dalek::SigningKey::from_bytes(secret_key);
    let bytes = canonical_manifest_bytes(manifest)?;
    let sig = sk.sign(&bytes);
    manifest.signature = hex::encode(sig.to_bytes());
    Ok(())
}

/// Hex-encoded ed25519 public key -> raw 32 bytes.
pub fn parse_public_key(hex_key: &str) -> Result<[u8; 32], String> {
    let bytes = hex::decode(hex_key).map_err(|e| format!("public key hex: {e}"))?;
    if bytes.len() != 32 {
        return Err("public key must be 32 bytes".into());
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

/// Hex-encoded ed25519 secret key (64 bytes: seed+pub, or 32-byte seed) -> signing key bytes.
pub fn parse_secret_key(hex_key: &str) -> Result<[u8; 32], String> {
    let bytes = hex::decode(hex_key).map_err(|e| format!("secret key hex: {e}"))?;
    // Accept a 32-byte seed or a 64-byte (seed||pub) encoding.
    let seed: &[u8] = if bytes.len() == 64 {
        &bytes[..32]
    } else if bytes.len() == 32 {
        &bytes
    } else {
        return Err("secret key must be 32 or 64 bytes".into());
    };
    let mut out = [0u8; 32];
    out.copy_from_slice(seed);
    Ok(out)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), String> {
    let actual = sha256_hex(bytes);
    if actual.eq_ignore_ascii_case(expected_hex) {
        Ok(())
    } else {
        Err(format!(
            "SHA-256 mismatch: expected {expected_hex}, got {actual}"
        ))
    }
}

/// Fetch the manifest from `url` and verify its signature.
pub fn fetch_verified_manifest(url: &str, public_key: &[u8; 32]) -> Result<Manifest, String> {
    let response = reqwest::blocking::get(url).map_err(|e| format!("GET {url}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("GET {url}: HTTP {}", response.status()));
    }
    let body = response
        .bytes()
        .map_err(|e| format!("read body {url}: {e}"))?;
    let manifest: Manifest =
        serde_json::from_slice(&body).map_err(|e| format!("parse manifest: {e}"))?;
    verify_manifest(&manifest, public_key)?;
    Ok(manifest)
}

/// Download `url` to bytes (used for the package).
pub fn download(url: &str) -> Result<Vec<u8>, String> {
    let response = reqwest::blocking::get(url).map_err(|e| format!("GET {url}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("GET {url}: HTTP {}", response.status()));
    }
    response
        .bytes()
        .map(|b| b.to_vec())
        .map_err(|e| format!("read body {url}: {e}"))
}

/// Extract a ZIP into `dest` (created if needed), writing each entry.
/// Rejects path traversal (via enclosed_name) and archives that are implausibly
/// large or numerous (zip-bomb protection).
pub fn extract_zip(zip_bytes: &[u8], dest: &Path) -> Result<(), String> {
    const MAX_ENTRIES: usize = 2000;
    const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB uncompressed

    std::fs::create_dir_all(dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
    let mut reader = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes))
        .map_err(|e| format!("open zip: {e}"))?;
    if reader.len() > MAX_ENTRIES {
        return Err(format!(
            "zip has too many entries ({} > {MAX_ENTRIES})",
            reader.len()
        ));
    }
    let mut total: u64 = 0;
    for i in 0..reader.len() {
        let mut entry = reader
            .by_index(i)
            .map_err(|e| format!("zip entry {i}: {e}"))?;
        let Some(path) = entry.enclosed_name() else {
            return Err(format!("unsafe zip entry path: {}", entry.name()));
        };
        total = total.saturating_add(entry.size());
        if total > MAX_TOTAL_BYTES {
            return Err("zip uncompressed size exceeds safety limit (possible zip bomb)".into());
        }
        let out_path = dest.join(path);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)
                .map_err(|e| format!("create {}: {e}", out_path.display()))?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create {}: {e}", parent.display()))?;
            }
            let mut file = std::fs::File::create(&out_path)
                .map_err(|e| format!("create {}: {e}", out_path.display()))?;
            std::io::copy(&mut entry, &mut file)
                .map_err(|e| format!("write {}: {e}", out_path.display()))?;
        }
    }
    Ok(())
}

/// Extract `zip_bytes` into a fresh directory under `base` and return its path.
pub fn stage_package(zip_bytes: &[u8], base: &Path) -> Result<PathBuf, String> {
    let stage = base.join("package");
    let _ = std::fs::remove_dir_all(&stage);
    extract_zip(zip_bytes, &stage)?;
    Ok(stage)
}

fn exe_name() -> &'static str {
    if cfg!(windows) { "nova.exe" } else { "nova" }
}

/// Run `<dir>/nova.exe --version` and return its stdout, used to verify a
/// staged/new installation is runnable.
fn verify_installation(dir: &Path) -> Result<String, String> {
    let exe = dir.join(exe_name());
    if !exe.exists() {
        return Err(format!("missing {}", exe.display()));
    }
    let output = std::process::Command::new(&exe)
        .arg("--version")
        .output()
        .map_err(|e| format!("run {}: {e}", exe.display()))?;
    if !output.status.success() {
        return Err(format!(
            "{} --version failed: {}",
            exe.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Apply a staged package into `install_dir`, with backup and rollback.
///
/// 1. Verify the staged `nova.exe` runs (`--version`).
/// 2. Copy the current `install_dir` to `backup_dir`.
/// 3. Copy the staged contents over `install_dir`.
/// 4. Verify the new installation runs; on any failure, restore the backup.
///
/// User data outside `install_dir` is never touched.
pub fn apply_and_rollback(
    install_dir: &Path,
    stage_dir: &Path,
    backup_dir: &Path,
) -> Result<String, String> {
    // 1. Verify the new build runs before changing anything.
    let new_version = verify_installation(stage_dir)?;

    // 2. Back up the current install.
    if backup_dir.exists() {
        std::fs::remove_dir_all(backup_dir).map_err(|e| format!("clear backup: {e}"))?;
    }
    if install_dir.exists() {
        copy_dir(install_dir, backup_dir)?;
    }

    // 3. Swap in the new files (overwrite). Backup holds the originals.
    if let Err(err) = copy_overlay(stage_dir, install_dir) {
        rollback(install_dir, backup_dir);
        return Err(format!("apply failed, rolled back: {err}"));
    }

    // 4. Verify the new installation.
    match verify_installation(install_dir) {
        Ok(_) => Ok(new_version),
        Err(err) => {
            rollback(install_dir, backup_dir);
            Err(format!(
                "new installation failed verification, rolled back: {err}"
            ))
        }
    }
}

fn rollback(install_dir: &Path, backup_dir: &Path) {
    // Restore the backup over the install dir (best effort; the backup is the
    // last known-good state).
    if backup_dir.exists() {
        let _ = std::fs::remove_dir_all(install_dir);
        let _ = copy_dir(backup_dir, install_dir);
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("create {}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("read {}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &target)?;
        } else {
            std::fs::copy(&path, &target)
                .map_err(|e| format!("copy {} -> {}: {e}", path.display(), target.display()))?;
        }
    }
    Ok(())
}

fn copy_overlay(from: &Path, into: &Path) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|e| format!("create {}: {e}", into.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("read {}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let target = into.join(entry.file_name());
        if path.is_dir() {
            copy_overlay(&path, &target)?;
        } else {
            std::fs::copy(&path, &target)
                .map_err(|e| format!("copy {} -> {}: {e}", path.display(), target.display()))?;
        }
    }
    Ok(())
}

fn copy_overlay_exclude(from: &Path, into: &Path, exclude: &[&str]) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|e| format!("create {}: {e}", into.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("read {}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if exclude.iter().any(|e| *e == name.to_str().unwrap_or("")) {
            continue;
        }
        let path = entry.path();
        let target = into.join(name);
        if path.is_dir() {
            copy_overlay_exclude(&path, &target, exclude)?;
        } else {
            std::fs::copy(&path, &target)
                .map_err(|e| format!("copy {} -> {}: {e}", path.display(), target.display()))?;
        }
    }
    Ok(())
}

/// Apply a staged package when the running nova.exe/nova-updater.exe lock the
/// install directory. Replaces everything except the two running executables,
/// stages the new ones as *.new.exe, waits for the running nova.exe to exit,
/// then replaces it and verifies. The new helper is left as
/// nova-updater.new.exe for the next nova.exe start (which swaps it in).
pub fn apply_wait(install_dir: &Path, stage_dir: &Path) -> Result<String, String> {
    let _new_version = verify_installation(stage_dir)?;
    let backup = install_dir.with_file_name("nova-backup-wait");
    let _ = std::fs::remove_dir_all(&backup);
    if install_dir.exists() {
        copy_dir(install_dir, &backup)?;
    }
    if let Err(e) = copy_overlay_exclude(stage_dir, install_dir, &["nova.exe", "nova-updater.exe"])
    {
        rollback(install_dir, &backup);
        return Err(format!("apply failed, rolled back: {e}"));
    }
    let _ = std::fs::remove_file(install_dir.join("nova.new.exe"));
    let _ = std::fs::copy(stage_dir.join("nova.exe"), install_dir.join("nova.new.exe"));
    let _ = std::fs::copy(
        stage_dir.join("nova-updater.exe"),
        install_dir.join("nova-updater.new.exe"),
    );

    let mut replaced = false;
    for _ in 0..120 {
        match std::fs::copy(stage_dir.join("nova.exe"), install_dir.join("nova.exe")) {
            Ok(_) => {
                replaced = true;
                break;
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(500)),
        }
    }
    if !replaced {
        rollback(install_dir, &backup);
        return Err("timed out replacing the running nova.exe".into());
    }
    match verify_installation(install_dir) {
        Ok(v) => {
            let _ = std::fs::remove_dir_all(&backup);
            Ok(v)
        }
        Err(e) => {
            rollback(install_dir, &backup);
            Err(format!(
                "new installation failed verification, rolled back: {e}"
            ))
        }
    }
}

// ---- configuration -------------------------------------------------------

pub struct UpdateConfig {
    pub manifest_url: String,
    pub public_key_hex: String,
    pub channel: String,
    pub install_dir: PathBuf,
}

impl UpdateConfig {
    /// Load from environment overrides, falling back to defaults (no official
    /// release source configured until a deploy provides one). This lets the
    /// updater be tested against a local server and makes the update source
    /// configurable without recompiling.
    pub fn from_env() -> Result<Self, String> {
        // Runtime env var wins; else the value baked in at build time (via
        // build.rs); else the dev placeholder. Lets a released binary know its
        // update endpoint/trust key while still allowing overrides.
        let manifest_override = std::env::var_os("NOVA_UPDATE_MANIFEST_URL").is_some();
        let pubkey_override = std::env::var_os("NOVA_UPDATE_PUBKEY").is_some();
        let manifest_url = std::env::var("NOVA_UPDATE_MANIFEST_URL").unwrap_or_else(|_| {
            option_env!("NOVA_UPDATE_MANIFEST_URL")
                .map(|s| s.to_string())
                .unwrap_or_else(|| "https://OFFICIAL_RELEASE_URL/manifest.json".to_string())
        });
        let public_key_hex = std::env::var("NOVA_UPDATE_PUBKEY").unwrap_or_else(|_| {
            option_env!("NOVA_UPDATE_PUBKEY")
                .map(|s| s.to_string())
                .unwrap_or_else(|| "OFFICIAL_PUBLIC_KEY_PLACEHOLDER".to_string())
        });
        if !manifest_override
            && !pubkey_override
            && (manifest_url.contains("OFFICIAL_RELEASE_URL")
                || public_key_hex == "OFFICIAL_PUBLIC_KEY_PLACEHOLDER")
        {
            return Err(
                "update not configured: no manifest URL/public key baked in; \
                 set NOVA_UPDATE_MANIFEST_URL/NOVA_UPDATE_PUBKEY or rebuild with them"
                    .to_string(),
            );
        }
        let channel = std::env::var("NOVA_UPDATE_CHANNEL")
            .ok()
            .filter(|c| c == "stable" || c == "dev")
            .unwrap_or_else(saved_channel);
        let install_dir = std::env::var("NOVA_UPDATE_INSTALL_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| default_install_dir());
        Ok(Self {
            manifest_url,
            public_key_hex,
            channel,
            install_dir,
        })
    }

    pub fn public_key(&self) -> Result<[u8; 32], String> {
        parse_public_key(&self.public_key_hex)
    }
}

pub fn default_install_dir() -> PathBuf {
    // Same layout the installer uses: %LOCALAPPDATA%\Programs\Nova
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join("Programs").join("Nova");
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

// ---- update channel (stable/dev) -------------------------------------------
//
// The channel is persisted outside the install directory (so updates never
// clobber it) and can be inspected/changed via `nova update --channel`.

pub fn user_config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let p = PathBuf::from(local).join("Nova");
            let _ = std::fs::create_dir_all(&p);
            return p;
        }
    }
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let p = base.join(".nova");
    let _ = std::fs::create_dir_all(&p);
    p
}

fn channel_path() -> PathBuf {
    user_config_dir().join("channel")
}

/// The persisted channel ("stable" or "dev"), defaulting to "stable".
pub fn saved_channel() -> String {
    std::fs::read_to_string(channel_path())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s == "stable" || s == "dev")
        .unwrap_or_else(|| "stable".to_string())
}

/// Set the update channel. Persists to the user config directory.
pub fn set_channel(channel: &str) -> Result<(), String> {
    if channel != "stable" && channel != "dev" {
        return Err("channel must be 'stable' or 'dev'".to_string());
    }
    std::fs::write(channel_path(), channel).map_err(|e| format!("write channel: {e}"))?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct UpdateStatus {
    pub installed_version: String,
    pub available_version: String,
    pub channel: String,
    pub release_notes: String,
    pub has_update: bool,
    pub minimum_updater_version: String,
}

/// Check for an update (downloads nothing).
pub fn check(config: &UpdateConfig, installed_version: &str) -> Result<UpdateStatus, String> {
    let key = config.public_key()?;
    let manifest = fetch_verified_manifest(&config.manifest_url, &key)?;
    if manifest.product != MANIFEST_PRODUCT {
        return Err(format!(
            "manifest product is '{}', expected '{}'",
            manifest.product, MANIFEST_PRODUCT
        ));
    }
    // Channel filter: a stable client does not get dev-channel releases, and vice
    // versa, unless the channel matches. If the manifest channel differs, treat
    // as "not applicable" for this channel (has_update = false).
    let channel_matches = manifest.channel == config.channel;
    let newer = crate::version::compare(&manifest.version, installed_version).is_gt();
    let updater_ok =
        crate::version::compare(installed_version, &manifest.minimum_updater_version).is_ge();
    Ok(UpdateStatus {
        installed_version: installed_version.to_string(),
        available_version: manifest.version.clone(),
        channel: manifest.channel.clone(),
        release_notes: manifest.release_notes.clone(),
        has_update: channel_matches && newer && updater_ok,
        minimum_updater_version: manifest.minimum_updater_version.clone(),
    })
}

/// Download the package, verify its SHA-256, and extract to `stage_dir`.
pub fn download_and_stage(manifest: &Manifest, stage_dir: &Path) -> Result<(), String> {
    let bytes = download(&manifest.package_url)?;
    verify_sha256(&bytes, &manifest.package_sha256)?;
    let _ = std::fs::remove_dir_all(stage_dir);
    extract_zip(&bytes, stage_dir)
}

/// Sign a manifest file (JSON) in place with a hex-encoded ed25519 secret key.
/// Intended for release tooling/tests; the private key must come from a secure
/// source and never ships with Nova.
pub fn sign_manifest_file(manifest_path: &Path, secret_key_hex: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(manifest_path).map_err(|e| format!("read manifest: {e}"))?;
    let mut manifest: Manifest =
        serde_json::from_str(&text).map_err(|e| format!("parse manifest: {e}"))?;
    let secret = parse_secret_key(secret_key_hex)?;
    sign_manifest(&mut manifest, &secret)?;
    let out =
        serde_json::to_string_pretty(&manifest).map_err(|e| format!("serialize manifest: {e}"))?;
    std::fs::write(manifest_path, out).map_err(|e| format!("write manifest: {e}"))
}
