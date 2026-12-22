//! Centralized version reporting.
//!
//! The single source of truth is `Cargo.toml` (`version`), optionally
//! overridden by the `NOVA_VERSION` build environment variable (used by CI and
//! tests to build a specific release version). `build.rs` exports the resolved
//! value as `NOVA_VERSION`, which is read here so every component (exe,
//! updater config, release manifest) reports the same version.

/// The Nova version, e.g. "0.1.0".
pub const VERSION: &str = env!("NOVA_VERSION");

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

/// Semantic-version comparison (pre-release suffixes sort after the release).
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
