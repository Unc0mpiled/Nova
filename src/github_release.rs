//! GitHub Releases API update source.
//!
//! Contacts the GitHub Releases API for https://github.com/Unc0mpiled/Nova,
//! parses the latest release, filters drafts and prereleases, locates the
//! Windows x64 asset plus a release-provided SHA256SUMS asset, and verifies
//! downloads against those checksums.
//!
//! No GitHub account is required: the public API is used unauthenticated.
//! Network timeouts and rate-limit responses are handled explicitly.
//!
//! The API base URL defaults to https://api.github.com/repos/Unc0mpiled/Nova
//! and can be overridden with NOVA_GITHUB_API_BASE so tests can point at a
//! local server returning canned responses.

use std::time::Duration;

use serde::Deserialize;

use crate::updater::verify_sha256;

/// Default GitHub Releases API base URL for the Nova repository.
pub const DEFAULT_BASE_URL: &str = "https://api.github.com/repos/Unc0mpiled/Nova";

/// Reasonable per-request network timeout.
const REQUEST_TIMEOUT_SECS: u64 = 30;

/// A release asset from the GitHub Releases API.
#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

/// A release from the GitHub Releases API.
#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// Result of checking for updates.
#[derive(Debug, Clone)]
pub struct UpdateStatus {
    pub installed_version: String,
    pub available_version: String,
    pub release: Release,
    pub has_update: bool,
    pub release_notes: String,
    pub published_at: Option<String>,
    pub download_size: Option<u64>,
}

/// Build a reqwest blocking client with a fixed timeout.
pub fn api_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
        .build()
        .map_err(|e| format!("build HTTP client: {e}"))
}

/// API base URL, overridable via NOVA_GITHUB_API_BASE (tests use a local server).
pub fn base_url() -> String {
    std::env::var("NOVA_GITHUB_API_BASE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
}

/// Fetch the latest release from the GitHub Releases API.
///
/// The `/releases/latest` endpoint already excludes drafts and prereleases.
/// Returns an error on network failure, HTTP errors, or invalid payloads.
pub fn fetch_latest_release(
    client: &reqwest::blocking::Client,
    base: &str,
) -> Result<Release, String> {
    let url = format!("{base}/releases/latest");
    let response = client
        .get(&url)
        .header("User-Agent", "Nova Updater")
        .send()
        .map_err(|e| format!("GET {url}: {e}"))?;

    let status = response.status();
    if status.is_client_error() && status.as_u16() == 404 {
        return Err("no releases found for this repository".to_string());
    }
    if status.as_u16() == 403 && rate_limited(&response) {
        return Err("GitHub API rate limit exceeded; try again later or authenticate".to_string());
    }
    if !status.is_success() {
        return Err(format!("GET {url}: HTTP {}", status));
    }

    let release: Release = serde_json::from_str(
        &response
            .text()
            .map_err(|e| format!("read body {url}: {e}"))?,
    )
    .map_err(|e| format!("parse release from {url}: {e}"))?;
    Ok(release)
}

/// Fetch all releases from the GitHub Releases API (first page).
///
/// Used by `latest_stable` so draft/prerelease filtering happens in our code
/// and is directly testable.
pub fn fetch_releases(
    client: &reqwest::blocking::Client,
    base: &str,
) -> Result<Vec<Release>, String> {
    let url = format!("{base}/releases");
    let response = client
        .get(&url)
        .header("User-Agent", "Nova Updater")
        .send()
        .map_err(|e| format!("GET {url}: {e}"))?;

    let status = response.status();
    if status.as_u16() == 404 {
        return Ok(vec![]);
    }
    if status.as_u16() == 403 && rate_limited(&response) {
        return Err("GitHub API rate limit exceeded; try again later or authenticate".to_string());
    }
    if !status.is_success() {
        return Err(format!("GET {url}: HTTP {}", status));
    }

    let releases: Vec<Release> = serde_json::from_str(
        &response
            .text()
            .map_err(|e| format!("read body {url}: {e}"))?,
    )
    .map_err(|e| format!("parse releases from {url}: {e}"))?;
    Ok(releases)
}

/// Return the latest non-draft, non-prerelease release with the highest
/// version, or `None` if there are no stable releases.
pub fn latest_stable(releases: &[Release]) -> Option<&Release> {
    releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .max_by(|a, b| {
            let av = crate::version::strip_leading_v(&a.tag_name);
            let bv = crate::version::strip_leading_v(&b.tag_name);
            crate::version::compare(av, bv)
        })
}

fn rate_limited(response: &reqwest::blocking::Response) -> bool {
    response
        .headers()
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u32>().ok())
        .map(|remaining| remaining == 0)
        .unwrap_or(false)
}

/// Check whether an update is available for `installed_version`.
///
/// Returns `has_update = false` when the latest release is not newer than the
/// installed version (including when it is older or equal). Drafts and
/// prereleases are ignored by the `/releases/latest` endpoint.
pub fn check_for_update(
    client: &reqwest::blocking::Client,
    base: &str,
    installed_version: &str,
) -> Result<UpdateStatus, String> {
    let release = fetch_latest_release(client, base)?;
    let available = crate::version::strip_leading_v(&release.tag_name);
    let newer = crate::version::compare(available, installed_version).is_gt();
    let windows_asset = find_windows_x64_asset(&release);
    let download_size = windows_asset.as_ref().map(|a| a.size);
    Ok(UpdateStatus {
        installed_version: installed_version.to_string(),
        available_version: available.to_string(),
        release: release.clone(),
        has_update: newer,
        release_notes: release.body.clone().unwrap_or_default(),
        published_at: release.published_at.clone(),
        download_size,
    })
}

/// Find the Windows x64 release asset (Nova-*-windows-x64.zip).
pub fn find_windows_x64_asset(release: &Release) -> Option<&Asset> {
    release
        .assets
        .iter()
        .find(|a| a.name.ends_with("-windows-x64.zip"))
}

/// Find the release-provided SHA256SUMS asset.
pub fn find_checksums_asset(release: &Release) -> Option<&Asset> {
    release.assets.iter().find(|a| a.name == "SHA256SUMS")
}

/// Download `url` bytes.
pub fn download(client: &reqwest::blocking::Client, url: &str) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .header("User-Agent", "Nova Updater")
        .send()
        .map_err(|e| format!("GET {url}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("GET {url}: HTTP {}", response.status()));
    }
    response
        .bytes()
        .map(|b| b.to_vec())
        .map_err(|e| format!("read body {url}: {e}"))
}

/// Parse SHA256SUMS text and return the expected hash for `filename`.
///
/// Lines are expected in `<hex>  <name>` or `<hex> <name>` form.
pub fn checksum_for<'a>(checksums: &'a str, filename: &str) -> Option<&'a str> {
    for line in checksums.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next().unwrap_or("");
        // Strip a leading "./" or path prefix; compare the leaf name.
        let leaf = name
            .split('/')
            .next_back()
            .unwrap_or(name)
            .split('\\')
            .next_back()
            .unwrap_or(name);
        if leaf == filename {
            return Some(hash);
        }
    }
    None
}

/// Download an asset and verify it against the checksums text.
pub fn download_and_verify(
    client: &reqwest::blocking::Client,
    asset: &Asset,
    checksums_text: &str,
) -> Result<Vec<u8>, String> {
    let bytes = download(client, &asset.browser_download_url)?;
    let expected = checksum_for(checksums_text, &asset.name)
        .ok_or_else(|| format!("no checksum entry for {} in release SHA256SUMS", asset.name))?;
    verify_sha256(&bytes, expected)
        .map_err(|e| format!("checksum verification failed for {}: {e}", asset.name))?;
    Ok(bytes)
}

/// Default client + base URL convenience wrapper (used by the CLI).
pub fn fetch_latest_release_default() -> Result<Release, String> {
    let client = api_client()?;
    let base = base_url();
    fetch_latest_release(&client, &base)
}

pub fn check_for_update_default(installed_version: &str) -> Result<UpdateStatus, String> {
    let client = api_client()?;
    let base = base_url();
    check_for_update(&client, &base, installed_version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::strip_leading_v;

    #[test]
    fn compare_github_versions() {
        assert_eq!(
            crate::version::compare(strip_leading_v("v1.1.0"), "1.0.0"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            crate::version::compare(strip_leading_v("v1.0.0"), "1.0.0"),
            std::cmp::Ordering::Equal
        );
        assert_eq!(
            crate::version::compare(strip_leading_v("v0.9.0"), "1.0.0"),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn finds_windows_x64_asset() {
        let rel = Release {
            tag_name: "v1.1.0".into(),
            name: None,
            body: None,
            published_at: None,
            draft: false,
            prerelease: false,
            assets: vec![
                Asset {
                    name: "Nova-1.1.0-macos.zip".into(),
                    browser_download_url: "http://x/macos.zip".into(),
                    size: 1,
                },
                Asset {
                    name: "Nova-1.1.0-windows-x64.zip".into(),
                    browser_download_url: "http://x/win.zip".into(),
                    size: 1234,
                },
            ],
        };
        let a = find_windows_x64_asset(&rel).unwrap();
        assert_eq!(a.name, "Nova-1.1.0-windows-x64.zip");
        assert_eq!(a.size, 1234);
    }

    #[test]
    fn finds_checksums_asset() {
        let rel = Release {
            tag_name: "v1.1.0".into(),
            name: None,
            body: None,
            published_at: None,
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: "SHA256SUMS".into(),
                browser_download_url: "http://x/sums".into(),
                size: 1,
            }],
        };
        assert!(find_checksums_asset(&rel).is_some());
    }

    #[test]
    fn checksum_for_matches_leaf_name() {
        let sums = "abc123  Nova-1.1.0-windows-x64.zip\n\
                    def456  Nova-Setup-x64.exe\n";
        assert_eq!(
            checksum_for(sums, "Nova-1.1.0-windows-x64.zip"),
            Some("abc123")
        );
        assert_eq!(checksum_for(sums, "Nova-Setup-x64.exe"), Some("def456"));
        assert_eq!(checksum_for(sums, "missing.zip"), None);
        // path prefixes and comments are tolerated
        let sums2 = "# comment\ndeadbeef  ./Nova-1.1.0-windows-x64.zip\n";
        assert_eq!(
            checksum_for(sums2, "Nova-1.1.0-windows-x64.zip"),
            Some("deadbeef")
        );
    }
}
