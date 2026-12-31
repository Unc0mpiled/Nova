//! Install/rollback machinery for Nova updates.
//!
//! Design:
//! - A release package (the Windows x64 zip) is extracted to a staging
//!   directory and only then swapped into the install directory (backing up
//!   the old install first). Any failure rolls back.
//! - User data outside the install directory is never touched.
//!
//! Package checksums are verified by the GitHub Releases client
//! (`nova::github_release`) against the release `SHA256SUMS`.

use std::path::{Path, PathBuf};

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
