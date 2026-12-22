// Build script: centralize the version.
//
// The canonical default version lives in Cargo.toml (`version`). The optional
// `NOVA_VERSION` environment variable overrides it, which CI/tests use to build
// a release under a specific version without editing Cargo.toml. The resolved
// version is exported as NOVA_VERSION for the crate to read at compile time so
// the exe, the updater config, and the release manifest all agree.
fn main() {
    let version = std::env::var("NOVA_VERSION")
        .or_else(|_| std::env::var("CARGO_PKG_VERSION"))
        .unwrap_or_else(|_| "0.1.0".to_string());
    println!("cargo:rustc-env=NOVA_VERSION={}", version);
    println!("cargo:rerun-if-env-changed=NOVA_VERSION");
    println!("cargo:rerun-if-changed=build.rs");

    // Update endpoint + signing public key, baked in at build time so a
    // distributed binary knows where to check for updates and which key to
    // trust. Operators can still override at runtime via the NOVA_UPDATE_*
    // environment variables. Leave unset for local/dev builds (placeholders).
    for (key, var) in [
        ("NOVA_UPDATE_MANIFEST_URL", "NOVA_UPDATE_MANIFEST_URL"),
        ("NOVA_UPDATE_PUBKEY", "NOVA_UPDATE_PUBKEY"),
    ] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                println!("cargo:rustc-env={key}={v}");
                println!("cargo:rerun-if-env-changed={var}");
            }
        }
    }
}
