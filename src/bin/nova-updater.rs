//! Standalone updater helper (`nova-updater`).
//!
//! This is a separate process so it can replace the running `nova.exe` (which
//! is locked while the current Nova is executing). It performs the verified
//! apply/rollback:
//!   nova-updater --apply <staged_dir|zip> --install-dir <dir>
//! and prints the newly installed version on success (non-zero exit + stderr
//! on failure, having rolled back).

use std::path::Path;

use nova::updater;

fn die(msg: &str) -> ! {
    eprintln!("nova-updater: {msg}");
    std::process::exit(1);
}

fn apply(path: &Path, install_dir: &Path, wait: bool) -> Result<String, String> {
    let staged = if path.is_dir() {
        path.to_path_buf()
    } else {
        // Treat as a zip: extract to a temp sibling.
        let temp = install_dir.with_file_name("nova-stage-tmp");
        let _ = std::fs::remove_dir_all(&temp);
        updater::extract_zip(
            &std::fs::read(path).map_err(|e| format!("read package: {e}"))?,
            &temp,
        )?;
        temp
    };
    let backup = install_dir.with_file_name("nova-backup-tmp");
    let _ = std::fs::remove_dir_all(&backup);
    let version = if wait {
        updater::apply_wait(install_dir, &staged)?
    } else {
        updater::apply_and_rollback(install_dir, &staged, &backup)?
    };
    let _ = std::fs::remove_dir_all(&backup);
    Ok(version)
}

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    // Parse `--flag value` pairs (consuming the value) plus boolean flags.
    let mut flags: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut i = 0usize;
    let value_flags = [
        "--apply",
        "--install-dir",
        "--verify-manifest",
        "--pubkey",
        "--package-sha",
    ];
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--help" | "-h" => {
                flags.insert("--help".into(), String::new());
                i += 1;
            }
            "--version" | "-V" | "version" => {
                flags.insert("version".into(), String::new());
                i += 1;
            }
            "--wait" => {
                flags.insert("--wait".into(), String::new());
                i += 1;
            }
            f if value_flags.contains(&f) => {
                let v = args.get(i + 1).cloned().unwrap_or_default();
                flags.insert(f.to_string(), v);
                i += 2;
            }
            other => {
                eprintln!("nova-updater: unexpected argument '{other}'");
                std::process::exit(2);
            }
        }
    }

    if flags.contains_key("--help") {
        println!("Usage: nova-updater --apply <staged_dir|zip> --install-dir <dir>");
        println!(
            "       nova-updater --verify-manifest <manifest.json> --pubkey <hex> [--package-sha <hex>]"
        );
        return;
    }
    if flags.contains_key("version") {
        println!("nova-updater {}", nova::version::VERSION);
        return;
    }

    if let Some(path) = flags.get("--apply") {
        let install = flags.get("--install-dir").cloned().unwrap_or_default();
        if path.is_empty() || install.is_empty() {
            eprintln!("nova-updater: --apply and --install-dir are required");
            std::process::exit(2);
        }
        match apply(
            Path::new(path),
            Path::new(&install),
            flags.contains_key("--wait"),
        ) {
            Ok(version) => {
                println!("{version}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("nova-updater: {e}");
                std::process::exit(1);
            }
        }
    } else if flags.contains_key("--verify-manifest") {
        let manifest = flags.get("--verify-manifest").cloned().unwrap_or_default();
        let pubkey = flags.get("--pubkey").cloned().unwrap_or_default();
        let pkg_sha = flags.get("--package-sha").cloned();
        if manifest.is_empty() || pubkey.is_empty() {
            eprintln!("nova-updater: --verify-manifest and --pubkey are required");
            std::process::exit(2);
        }
        let text = std::fs::read_to_string(&manifest)
            .unwrap_or_else(|e| die(&format!("read manifest: {e}")));
        let parsed: nova::updater::Manifest =
            serde_json::from_str(&text).unwrap_or_else(|e| die(&format!("parse manifest: {e}")));
        let key = updater::parse_public_key(&pubkey).unwrap_or_else(|e| die(&e));
        updater::verify_manifest(&parsed, &key).unwrap_or_else(|e| die(&e));
        if let Some(expected) = pkg_sha {
            if !parsed.package_sha256.eq_ignore_ascii_case(&expected) {
                die(&format!(
                    "package SHA-256 mismatch: manifest {} != expected {expected}",
                    parsed.package_sha256
                ));
            }
        }
        println!("manifest OK (version {})", parsed.version);
        std::process::exit(0);
    } else {
        eprintln!("Usage: nova-updater --apply <staged_dir|zip> --install-dir <dir>");
        std::process::exit(2);
    }
}
