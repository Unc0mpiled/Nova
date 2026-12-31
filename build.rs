// Build script: centralize the version.
//
// The canonical default version lives in Cargo.toml (`version`). The optional
// `NOVA_VERSION` environment variable overrides it, which CI/tests use to build
// a release under a specific version without editing Cargo.toml. The resolved
// version is exported as NOVA_VERSION for the crate to read at compile time so
// the exe reports the same version as Cargo.toml.
fn main() {
    let version = std::env::var("NOVA_VERSION")
        .or_else(|_| std::env::var("CARGO_PKG_VERSION"))
        .unwrap_or_else(|_| "0.1.0".to_string());
    println!("cargo:rustc-env=NOVA_VERSION={}", version);
    if let Ok(target) = std::env::var("TARGET") {
        println!("cargo:rustc-env=NOVA_TARGET_TRIPLE={target}");
    }
    println!("cargo:rerun-if-env-changed=NOVA_VERSION");
    println!("cargo:rerun-if-changed=build.rs");
}
