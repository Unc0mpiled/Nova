//! Integration tests for the GitHub Releases API update path using a local
//! mock HTTP server (canned responses; never contacts GitHub). Covers release
//! parsing, draft/prerelease filtering, new/no-update scenarios, invalid
//! metadata, checksum verification, and download failures.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nova::github_release::{self, Asset, Release, UpdateStatus};
use nova::updater;
use nova::version;

/// Minimal HTTP/1.1 server that serves pre-built files from a directory.
struct TestServer {
    addr: String,
    _handle: std::thread::JoinHandle<()>,
}

impl TestServer {
    fn start(root: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let root = Arc::new(root);
        let _handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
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
        Self { addr, _handle }
    }
}

/// Write a ZIP archive (contents at archive root) via PowerShell.
fn zip_directory(src: &Path, zip: &Path) {
    let ps = format!(
        "Compress-Archive -Path '{}/*' -DestinationPath '{}' -Force",
        src.display(),
        zip.display()
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
        .status()
        .expect("run powershell");
    assert!(status.success(), "Compress-Archive failed");
}

fn release_json(tag: &str, draft: bool, prerelease: bool, assets_json: &str) -> String {
    format!(
        r#"{{
  "tag_name": "{tag}",
  "name": "Nova {tag}",
  "body": "release notes for {tag}",
  "published_at": "2026-12-21T00:00:00Z",
  "draft": {draft},
  "prerelease": {prerelease},
  "assets": {assets_json}
}}"#
    )
}

fn asset_json(name: &str, url: &str, size: u64) -> String {
    format!(r#"{{ "name": "{name}", "browser_download_url": "{url}", "size": {size} }}"#)
}

fn release(tag: &str, draft: bool, prerelease: bool) -> Release {
    Release {
        tag_name: tag.into(),
        name: None,
        body: None,
        published_at: None,
        draft,
        prerelease,
        assets: vec![],
    }
}

#[test]
fn github_latest_stable_filters_drafts_and_prereleases() {
    let releases = vec![
        release("v1.2.0", true, false),
        release("v1.1.0-rc.1", false, true),
        release("v1.1.0", false, false),
        release("v1.0.0", false, false),
    ];
    let picked = github_release::latest_stable(&releases).unwrap();
    assert_eq!(picked.tag_name, "v1.1.0");
    assert!(!picked.draft);
    assert!(!picked.prerelease);
}

#[test]
fn github_latest_stable_none_when_all_draft_or_prerelease() {
    let releases = vec![
        release("v1.2.0", true, false),
        release("v1.1.0-rc.1", false, true),
    ];
    assert!(github_release::latest_stable(&releases).is_none());
}

fn build_release_fixture(root: &Path, base: &str, version: &str) -> (PathBuf, String) {
    let pkg = root.join("pkg");
    let _ = std::fs::remove_dir_all(&pkg);
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("nova.exe"), b"release fixture payload\n").unwrap();
    std::fs::write(pkg.join("marker.txt"), "release payload\n").unwrap();

    let zip = root.join(format!("Nova-{version}-windows-x64.zip"));
    zip_directory(&pkg, &zip);
    let sha = updater::sha256_hex(&std::fs::read(&zip).unwrap());
    let zip_size = std::fs::metadata(&zip).unwrap().len();

    let assets_json = format!(
        "{},\n  {}",
        asset_json(
            &format!("Nova-{version}-windows-x64.zip"),
            &format!("{base}/Nova-{version}-windows-x64.zip"),
            zip_size,
        ),
        asset_json("SHA256SUMS", &format!("{base}/SHA256SUMS"), 0),
    );

    let release = release_json(version, false, false, &format!("[{assets_json}]"));
    std::fs::create_dir_all(root.join("releases")).unwrap();
    std::fs::write(root.join("releases/latest"), release.as_bytes()).unwrap();

    let sums = format!("{sha}  Nova-{version}-windows-x64.zip\n");
    std::fs::write(root.join("SHA256SUMS"), sums.as_bytes()).unwrap();

    (zip, sha)
}

#[test]
fn github_check_detects_new_update() {
    let root = std::env::temp_dir().join(format!("nova_gh_new_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let server = TestServer::start(root.clone());
    let base = &server.addr;
    let client = github_release::api_client().unwrap();
    let _ = build_release_fixture(&root, base, "1.1.0");
    let status: UpdateStatus = github_release::check_for_update(&client, base, "0.1.0").unwrap();
    assert!(status.has_update, "should detect 1.1.0 over 0.1.0");
    assert_eq!(status.available_version, "1.1.0");
    assert_eq!(status.installed_version, "0.1.0");
    assert!(!status.release_notes.is_empty());
    assert!(status.download_size.is_some());
    drop(server);
}

#[test]
fn github_check_no_update_when_installed_is_newer() {
    let root = std::env::temp_dir().join(format!("nova_gh_noupd_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let server = TestServer::start(root.clone());
    let base = &server.addr;
    let client = github_release::api_client().unwrap();
    let _ = build_release_fixture(&root, base, "1.1.0");
    let status = github_release::check_for_update(&client, base, "2.0.0").unwrap();
    assert!(!status.has_update, "2.0.0 is newer than 1.1.0, no update");
    assert_eq!(status.available_version, "1.1.0");
    drop(server);
}

#[test]
fn github_check_no_update_when_equal() {
    let root = std::env::temp_dir().join(format!("nova_gh_eq_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let server = TestServer::start(root.clone());
    let base = &server.addr;
    let client = github_release::api_client().unwrap();
    let _ = build_release_fixture(&root, base, "1.1.0");
    let status = github_release::check_for_update(&client, base, "1.1.0").unwrap();
    assert!(!status.has_update, "equal versions: no update");
    assert_eq!(status.available_version, "1.1.0");
    drop(server);
}

#[test]
fn github_check_rejects_invalid_metadata() {
    let root = std::env::temp_dir().join(format!("nova_gh_badjson_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(root.join("releases")).unwrap();
    std::fs::write(root.join("releases/latest"), b"{ not valid json }").unwrap();

    let server = TestServer::start(root.clone());
    let client = github_release::api_client().unwrap();
    let err = github_release::check_for_update(&client, &server.addr, "0.1.0").unwrap_err();
    assert!(
        err.contains("parse") || err.contains("JSON") || err.contains("expected"),
        "expected parse error, got: {err}"
    );
    drop(server);
}

#[test]
fn github_check_network_failure() {
    // Nothing listening on this port.
    let client = github_release::api_client().unwrap();
    let err = github_release::check_for_update(&client, "http://127.0.0.1:9", "0.1.0").unwrap_err();
    assert!(
        err.contains("GET") || err.contains("connect") || err.contains("connection"),
        "expected network error, got: {err}"
    );
}

#[test]
fn github_download_verify_ok_and_mismatch() {
    let root = std::env::temp_dir().join(format!("nova_gh_sha_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let server = TestServer::start(root.clone());
    let base = &server.addr;
    let client = github_release::api_client().unwrap();
    let (_zip, _sha) = build_release_fixture(&root, base, "1.1.0");
    let asset = Asset {
        name: "Nova-1.1.0-windows-x64.zip".into(),
        browser_download_url: format!("{base}/Nova-1.1.0-windows-x64.zip"),
        size: 0,
    };
    let sums = std::fs::read_to_string(root.join("SHA256SUMS")).unwrap();

    // Correct checksum -> Ok.
    let bytes = github_release::download_and_verify(&client, &asset, &sums).unwrap();
    assert!(!bytes.is_empty());

    // Wrong checksum -> Err.
    let bad =
        github_release::download_and_verify(&client, &asset, "0000  Nova-1.1.0-windows-x64.zip\n");
    assert!(bad.is_err(), "expected checksum mismatch, got: {bad:?}");

    // Missing checksum entry -> Err.
    let missing =
        github_release::download_and_verify(&client, &asset, "deadbeef  Some-other-file.zip\n");
    assert!(
        missing.is_err(),
        "expected missing entry error, got: {missing:?}"
    );
    drop(server);
}

#[test]
fn github_version_comparison_matches_semver() {
    // GitHub tags carry a leading "v"; strip before comparing.
    assert_eq!(
        version::compare(version::strip_leading_v("v1.1.0"), "1.0.0"),
        std::cmp::Ordering::Greater
    );
    assert_eq!(
        version::compare(version::strip_leading_v("v1.0.0"), "1.0.0"),
        std::cmp::Ordering::Equal
    );
    assert_eq!(
        version::compare(version::strip_leading_v("v0.9.0"), "1.0.0"),
        std::cmp::Ordering::Less
    );
    // pre-release tags are not newer than the release.
    assert_eq!(
        version::compare(version::strip_leading_v("v1.1.0-rc.1"), "1.1.0"),
        std::cmp::Ordering::Less
    );
}
