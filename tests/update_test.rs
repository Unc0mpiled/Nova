//! End-to-end tests for the update system using a locally signed release and a
//! throwaway dev Ed25519 keypair (test-only, never shipped). Spins a tiny local
//! HTTP server, builds a package, and exercises the real updater library:
//! signature verification, SHA-256 verification, staged apply, and rollback.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use nova::updater::{self, Manifest, UpdateConfig};

/// A fixed dev-only Ed25519 keypair (test fixture, not a real release key).
const DEV_SEED: [u8; 32] = [7u8; 32];

fn dev_keypair() -> ([u8; 32], [u8; 32]) {
    let secret = DEV_SEED;
    let public = {
        use ed25519_dalek::{SigningKey, VerifyingKey};
        let sk = SigningKey::from_bytes(&secret);
        let vk: VerifyingKey = sk.verifying_key();
        let mut out = [0u8; 32];
        out.copy_from_slice(&vk.to_bytes());
        out
    };
    (secret, public)
}

/// Minimal HTTP/1.1 server that serves pre-built files from a directory.
struct TestServer {
    addr: String,
    handle: std::thread::JoinHandle<()>,
}

impl TestServer {
    fn start(root: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let root = Arc::new(root);
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let req = String::from_utf8_lossy(&buf);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let file = root.join(path.trim_start_matches('/'));
                match std::fs::read(&file) {
                    Ok(bytes) => {
                        let body = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bytes.len()
                        );
                        let _ = stream.write_all(body.as_bytes());
                        let _ = stream.write_all(&bytes);
                    }
                    Err(_) => {
                        let body = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(body);
                    }
                }
            }
        });
        Self { addr, handle }
    }
}

fn write_package(dir: &Path, exe: &Path, marker: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::copy(exe, dir.join("nova.exe")).unwrap();
    std::fs::write(dir.join(marker), "package-marker\n").unwrap();
    dir.to_path_buf()
}

/// Zip a directory (contents at the archive root) using PowerShell Compress-Archive.
fn zip_directory(src: &Path, zip: &Path) -> PathBuf {
    let src_str = src.display().to_string();
    let zip_str = zip.display().to_string();
    let ps = format!("Compress-Archive -Path '{src_str}\\*' -DestinationPath '{zip_str}' -Force");
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
        .status()
        .expect("run powershell");
    assert!(status.success(), "Compress-Archive failed");
    zip.to_path_buf()
}

fn manifest_json(
    version: &str,
    package_sha256: &str,
    package_url: &str,
    secret: &[u8; 32],
) -> Manifest {
    let mut m = Manifest {
        product: "Nova".into(),
        version: version.into(),
        channel: "stable".into(),
        platform: "windows-x64".into(),
        minimum_updater_version: "0.1.0".into(),
        release_date: "2026-12-21".into(),
        release_notes: "test release".into(),
        package_url: package_url.into(),
        package_sha256: package_sha256.into(),
        min_windows: None,
        signature: String::new(),
    };
    updater::sign_manifest(&mut m, secret).unwrap();
    m
}

fn config_for(server: &TestServer, pubkey: [u8; 32], install: &Path) -> UpdateConfig {
    UpdateConfig {
        manifest_url: format!("http://{}/manifest.json", server.addr),
        public_key_hex: hex::encode(pubkey),
        channel: "stable".into(),
        install_dir: install.to_path_buf(),
    }
}

fn copy_current_exe(dest: &Path) {
    let exe = env!("CARGO_BIN_EXE_nova");
    std::fs::copy(exe, dest.join("nova.exe")).unwrap();
}

#[test]
fn updater_check_detects_new_version() {
    let (_secret, pubkey) = dev_keypair();
    let tmp = std::env::temp_dir().join(format!("nova_upd_check_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let pkg = write_package(
        &tmp.join("pkg"),
        Path::new(env!("CARGO_BIN_EXE_nova")),
        "new-marker.txt",
    );
    let zip = zip_directory(&pkg, &tmp.join("Nova-0.2.0-x64.zip"));
    let sha = updater::sha256_hex(&std::fs::read(&zip).unwrap());
    let server = TestServer::start(tmp.clone());
    let manifest = manifest_json(
        "0.2.0",
        &sha,
        &format!("http://{}/Nova-0.2.0-x64.zip", server.addr),
        &_secret,
    );
    std::fs::write(
        tmp.join("manifest.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();

    let install = tmp.join("install");
    std::fs::create_dir_all(&install).unwrap();
    copy_current_exe(&install);
    std::fs::write(install.join("old-marker.txt"), "old\n").unwrap();

    let cfg = config_for(&server, pubkey, &install);
    let status = updater::check(&cfg, "0.1.0").unwrap();
    assert!(status.has_update, "should detect 0.2.0 update");
    assert_eq!(status.available_version, "0.2.0");
    assert_eq!(status.installed_version, "0.1.0");
    let _ = server.handle;
}

#[test]
fn updater_download_verify_and_apply() {
    let (_secret, pubkey) = dev_keypair();
    let tmp = std::env::temp_dir().join(format!("nova_upd_apply_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let pkg = write_package(
        &tmp.join("pkg"),
        Path::new(env!("CARGO_BIN_EXE_nova")),
        "new-marker.txt",
    );
    let zip = zip_directory(&pkg, &tmp.join("Nova-0.2.0-x64.zip"));
    let sha = updater::sha256_hex(&std::fs::read(&zip).unwrap());
    let server = TestServer::start(tmp.clone());
    let manifest = manifest_json(
        "0.2.0",
        &sha,
        &format!("http://{}/Nova-0.2.0-x64.zip", server.addr),
        &_secret,
    );
    std::fs::write(
        tmp.join("manifest.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();

    let install = tmp.join("install");
    std::fs::create_dir_all(&install).unwrap();
    copy_current_exe(&install);
    std::fs::write(install.join("old-marker.txt"), "old\n").unwrap();
    let old_exe = std::fs::read(install.join("nova.exe")).unwrap();

    let cfg = config_for(&server, pubkey, &install);
    let status = updater::check(&cfg, "0.1.0").unwrap();
    assert!(status.has_update);
    let verified =
        updater::fetch_verified_manifest(&cfg.manifest_url, &cfg.public_key().unwrap()).unwrap();
    assert_eq!(verified.version, "0.2.0");

    let stage = tmp.join("stage");
    updater::download_and_stage(&verified, &stage).unwrap();
    assert!(
        stage.join("nova.exe").exists(),
        "staged package has nova.exe"
    );
    assert!(
        stage.join("new-marker.txt").exists(),
        "staged package has sentinel"
    );

    let backup = tmp.join("backup");
    let new_version = updater::apply_and_rollback(&install, &stage, &backup).unwrap();
    // The staged binary is the same build; verify files were replaced/overlaid.
    assert!(
        install.join("new-marker.txt").exists(),
        "new marker present after apply"
    );
    assert_eq!(
        std::fs::read(install.join("nova.exe")).unwrap(),
        std::fs::read(stage.join("nova.exe")).unwrap(),
        "nova.exe replaced with package"
    );
    let _ = new_version;
    let _ = old_exe;
    let _ = server.handle;
}

#[test]
fn updater_rejects_bad_signature() {
    let (_secret, pubkey) = dev_keypair();
    let (wrong_secret, _wrong_pub) = dev_keypair_alt();
    let tmp = std::env::temp_dir().join(format!("nova_upd_sig_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let pkg = write_package(
        &tmp.join("pkg"),
        Path::new(env!("CARGO_BIN_EXE_nova")),
        "new-marker.txt",
    );
    let zip = zip_directory(&pkg, &tmp.join("Nova-0.2.0-x64.zip"));
    let sha = updater::sha256_hex(&std::fs::read(&zip).unwrap());
    let server = TestServer::start(tmp.clone());
    // Manifest signed with the WRONG key but published under the correct pubkey.
    let manifest = manifest_json(
        "0.2.0",
        &sha,
        &format!("http://{}/Nova-0.2.0-x64.zip", server.addr),
        &wrong_secret,
    );
    std::fs::write(
        tmp.join("manifest.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();

    let cfg = config_for(&server, pubkey, &tmp.join("install"));
    let err = updater::fetch_verified_manifest(&cfg.manifest_url, &cfg.public_key().unwrap())
        .unwrap_err();
    assert!(
        err.contains("signature"),
        "expected signature failure, got: {err}"
    );
}

#[test]
fn updater_rejects_bad_package_hash() {
    let (secret, pubkey) = dev_keypair();
    let tmp = std::env::temp_dir().join(format!("nova_upd_hash_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let bad_sha = "0".repeat(64);
    let pkg = write_package(
        &tmp.join("pkg"),
        Path::new(env!("CARGO_BIN_EXE_nova")),
        "new-marker.txt",
    );
    let _ = zip_directory(&pkg, &tmp.join("Nova-0.2.0-x64.zip"));
    let server = TestServer::start(tmp.clone());
    let manifest = manifest_json(
        "0.2.0",
        &bad_sha,
        &format!("http://{}/Nova-0.2.0-x64.zip", server.addr),
        &secret,
    );
    std::fs::write(
        tmp.join("manifest.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();

    let install = tmp.join("install");
    std::fs::create_dir_all(&install).unwrap();
    copy_current_exe(&install);
    std::fs::write(install.join("old-marker.txt"), "old\n").unwrap();
    let cfg = config_for(&server, pubkey, &install);
    let verified =
        updater::fetch_verified_manifest(&cfg.manifest_url, &cfg.public_key().unwrap()).unwrap();
    let stage = tmp.join("stage");
    let err = updater::download_and_stage(&verified, &stage).unwrap_err();
    assert!(err.contains("SHA-256"), "expected hash failure, got: {err}");
    // Install dir untouched (no apply happened).
    assert!(install.join("old-marker.txt").exists());
}

#[test]
fn updater_rolls_back_on_failed_verification() {
    let (secret, pubkey) = dev_keypair();
    let tmp = std::env::temp_dir().join(format!("nova_upd_rb_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    // Package whose "nova.exe" is not a runnable binary (fails --version).
    let badpkg = tmp.join("badpkg");
    std::fs::create_dir_all(&badpkg).unwrap();
    std::fs::write(badpkg.join("nova.exe"), b"this is not an executable").unwrap();
    std::fs::write(badpkg.join("new-marker.txt"), "new\n").unwrap();
    let zip = zip_directory(&badpkg, &tmp.join("Nova-0.2.0-x64.zip"));
    let sha = updater::sha256_hex(&std::fs::read(&zip).unwrap());
    let server = TestServer::start(tmp.clone());
    let manifest = manifest_json(
        "0.2.0",
        &sha,
        &format!("http://{}/Nova-0.2.0-x64.zip", server.addr),
        &secret,
    );
    std::fs::write(
        tmp.join("manifest.json"),
        serde_json::to_string(&manifest).unwrap(),
    )
    .unwrap();

    let install = tmp.join("install");
    std::fs::create_dir_all(&install).unwrap();
    copy_current_exe(&install);
    std::fs::write(install.join("old-marker.txt"), "old\n").unwrap();
    let original_exe = std::fs::read(install.join("nova.exe")).unwrap();
    let cfg = config_for(&server, pubkey, &install);
    let verified =
        updater::fetch_verified_manifest(&cfg.manifest_url, &cfg.public_key().unwrap()).unwrap();
    let stage = tmp.join("stage");
    updater::download_and_stage(&verified, &stage).unwrap();
    let backup = tmp.join("backup");
    let result = updater::apply_and_rollback(&install, &stage, &backup);
    assert!(
        result.is_err(),
        "apply should fail (staged nova.exe not runnable)"
    );
    // Rolled back: original nova.exe and old marker restored.
    assert_eq!(
        std::fs::read(install.join("nova.exe")).unwrap(),
        original_exe,
        "nova.exe restored after rollback"
    );
    assert!(
        install.join("old-marker.txt").exists(),
        "old marker restored after rollback"
    );
    assert!(
        !install.join("new-marker.txt").exists(),
        "bad package files not left behind"
    );
}

#[test]
fn updater_cli_verify_and_apply() {
    let (secret, pubkey) = dev_keypair();
    let tmp = std::env::temp_dir().join(format!("nova_upd_cli_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let pkg = write_package(
        &tmp.join("pkg"),
        Path::new(env!("CARGO_BIN_EXE_nova")),
        "new-marker.txt",
    );
    let zip = zip_directory(&pkg, &tmp.join("Nova-0.2.0-x64.zip"));
    let sha = updater::sha256_hex(&std::fs::read(&zip).unwrap());

    let mut m = Manifest {
        product: "Nova".into(),
        version: "0.2.0".into(),
        channel: "stable".into(),
        platform: "windows-x64".into(),
        minimum_updater_version: "0.1.0".into(),
        release_date: "2026-12-21".into(),
        release_notes: "cli test".into(),
        package_url: "https://example.com/p.zip".into(),
        package_sha256: sha.clone(),
        min_windows: None,
        signature: String::new(),
    };
    updater::sign_manifest(&mut m, &secret).unwrap();
    let manifest_path = tmp.join("manifest.json");
    std::fs::write(&manifest_path, serde_json::to_string(&m).unwrap()).unwrap();

    let helper = env!("CARGO_BIN_EXE_nova-updater");

    // Correct pubkey + matching package sha -> OK.
    let ok = Command::new(helper)
        .args(["--verify-manifest"])
        .arg(&manifest_path)
        .args(["--pubkey", &hex::encode(pubkey)])
        .args(["--package-sha", &sha])
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "verify with correct key failed: {}",
        String::from_utf8_lossy(&ok.stderr)
    );

    // Wrong pubkey -> rejected.
    let (_wrong_secret, wrong_pub) = dev_keypair_alt();
    let bad = Command::new(helper)
        .args(["--verify-manifest"])
        .arg(&manifest_path)
        .args(["--pubkey", &hex::encode(wrong_pub)])
        .output()
        .unwrap();
    assert!(!bad.status.success(), "verify with wrong key should fail");

    // CLI apply does a fresh install with backup/rollback.
    let install = tmp.join("install");
    let applied = Command::new(helper)
        .args(["--apply"])
        .arg(&zip)
        .args(["--install-dir", install.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        applied.status.success(),
        "cli apply failed: {}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert!(
        install.join("nova.exe").exists(),
        "cli apply installed nova.exe"
    );
    assert!(
        install.join("new-marker.txt").exists(),
        "cli apply installed sentinel"
    );
}

fn dev_keypair_alt() -> ([u8; 32], [u8; 32]) {
    let secret = [9u8; 32];
    let public = {
        use ed25519_dalek::SigningKey;
        let sk = SigningKey::from_bytes(&secret);
        let vk = sk.verifying_key();
        let mut out = [0u8; 32];
        out.copy_from_slice(&vk.to_bytes());
        out
    };
    (secret, public)
}
