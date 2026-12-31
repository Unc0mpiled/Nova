//! Centralized version reporting.
//!
//! The single source of truth is `Cargo.toml` (`version`), optionally
//! overridden by the `NOVA_VERSION` build environment variable (used by CI and
//! tests to build a release under a specific version without editing Cargo.toml). `build.rs` exports the resolved
//! value as `NOVA_VERSION`, which is read here so every component (exe,
//! release metadata) reports the same version.
//!
//! `build.rs` also exports `NOVA_TARGET_TRIPLE` (the cargo `TARGET` triple),
//! so `--version` / `--about` can report the real build target.

/// The Nova version, e.g. "0.1.1".
pub const VERSION: &str = env!("NOVA_VERSION");

/// The build target triple, e.g. "x86_64-pc-windows-msvc".
pub const TARGET_TRIPLE: &str = env!("NOVA_TARGET_TRIPLE");

/// Build profile: "debug" or "release".
pub const PROFILE: &str = if cfg!(debug_assertions) {
    "debug"
} else {
    "release"
};

/// Major/minor/patch components for comparison.
pub fn parts() -> (u64, u64, u64) {
    let mut it = VERSION.split(['.', '-']);
    let num =
        |it: &mut dyn Iterator<Item = &str>| it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let major = num(&mut it);
    let minor = num(&mut it);
    let patch = num(&mut it);
    (major, minor, patch)
}

/// Semantic-version comparison (pre-release suffixes sort before the release).
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let parse = |v: &str| -> ((u64, u64, u64), bool) {
        let core = v.split('-').next().unwrap_or(v);
        let pre = v.contains('-');
        let p: Vec<u64> = core.split('.').map(|x| x.parse().unwrap_or(0)).collect();
        let t = (
            p.first().copied().unwrap_or(0),
            p.get(1).copied().unwrap_or(0),
            p.get(2).copied().unwrap_or(0),
        );
        (t, pre)
    };
    let (ac, ap) = parse(a);
    let (bc, bp) = parse(b);
    match ac.cmp(&bc) {
        Ordering::Equal => {
            if ap == bp {
                Ordering::Equal
            } else if ap {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        }
        other => other,
    }
}

/// Strip a leading "v" from a version tag (GitHub tags are "v0.1.0").
pub fn strip_leading_v(v: &str) -> &str {
    v.strip_prefix('v').unwrap_or(v)
}

/// Human-readable one-line build summary for `--about`.
pub fn build_summary() -> String {
    format!(
        "Nova {version} ({profile}, {target})",
        version = VERSION,
        profile = PROFILE,
        target = TARGET_TRIPLE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parts() {
        // Cargo.toml version is 0.1.3 (no NOVA_VERSION override in tests).
        let (maj, min, pat) = parts();
        assert_eq!((maj, min, pat), (0, 1, 3));
    }

    #[test]
    fn compare_greater() {
        assert_eq!(compare("1.1.0", "1.0.0"), std::cmp::Ordering::Greater);
        assert_eq!(compare("1.0.1", "1.0.0"), std::cmp::Ordering::Greater);
        assert_eq!(compare("2.0.0", "1.9.9"), std::cmp::Ordering::Greater);
    }

    #[test]
    fn compare_equal() {
        assert_eq!(compare("1.0.0", "1.0.0"), std::cmp::Ordering::Equal);
        assert_eq!(compare("1.0.0", "1.0.0"), std::cmp::Ordering::Equal);
    }

    #[test]
    fn compare_less() {
        assert_eq!(compare("1.0.0", "1.1.0"), std::cmp::Ordering::Less);
        assert_eq!(compare("1.0.0", "1.0.1"), std::cmp::Ordering::Less);
        assert_eq!(compare("1.9.9", "2.0.0"), std::cmp::Ordering::Less);
    }

    #[test]
    fn compare_prerelease_sorts_before_release() {
        // 1.0.0-rc.1 < 1.0.0 (pre-release sorts before the release).
        assert_eq!(compare("1.0.0-rc.1", "1.0.0"), std::cmp::Ordering::Less);
        assert_eq!(compare("1.0.0", "1.0.0-rc.1"), std::cmp::Ordering::Greater);
        // identical pre-release tags are equal.
        assert_eq!(
            compare("1.0.0-rc.1", "1.0.0-rc.1"),
            std::cmp::Ordering::Equal
        );
    }

    #[test]
    fn compare_handles_leading_v() {
        assert_eq!(
            compare(strip_leading_v("v1.1.0"), "1.0.0"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare(strip_leading_v("v1.0.0"), strip_leading_v("v1.0.0")),
            std::cmp::Ordering::Equal
        );
    }

    #[test]
    fn build_summary_contains_version_and_target() {
        let s = build_summary();
        assert!(s.contains(VERSION));
        assert!(s.contains(TARGET_TRIPLE));
        assert!(s.contains(PROFILE));
    }
}
