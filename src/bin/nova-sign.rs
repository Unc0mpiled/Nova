//! Sign a release manifest (release tooling only — not shipped to end users).
//!
//! Usage:
//!   nova-sign <manifest.json> --key <hex-secret>
//!   nova-sign <manifest.json> --key-env NOVA_SIGNING_KEY
//!
//! Reads the manifest JSON, blanks/signs the canonical bytes, and writes the
//! signed manifest back. The secret key is passed at signing time (CI secret or
//! local env) and is never embedded in a binary or package.

use std::path::Path;

use nova::updater::{self, Manifest};

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Usage: nova-sign <manifest.json> --key <hex-secret> | --key-env <VAR>");
        return;
    }
    let path = args.first().cloned().unwrap_or_default();
    if path.is_empty() {
        eprintln!("Usage: nova-sign <manifest.json> --key <hex-secret> | --key-env <VAR>");
        std::process::exit(2);
    }

    let key_hex = if let Some(pos) = args.iter().position(|a| a == "--key") {
        args.get(pos + 1).cloned().unwrap_or_default()
    } else if let Some(pos) = args.iter().position(|a| a == "--key-env") {
        std::env::var(args.get(pos + 1).cloned().unwrap_or_default()).unwrap_or_default()
    } else {
        eprintln!("nova-sign: provide --key or --key-env");
        std::process::exit(2);
    };
    if key_hex.is_empty() {
        eprintln!("nova-sign: empty signing key");
        std::process::exit(1);
    }

    let manifest_path = Path::new(&path);
    let text = std::fs::read_to_string(manifest_path)
        .unwrap_or_else(|e| die(&format!("read {}: {e}", manifest_path.display())));
    let mut manifest: Manifest =
        serde_json::from_str(&text).unwrap_or_else(|e| die(&format!("parse manifest: {e}")));
    updater::sign_manifest(
        &mut manifest,
        &updater::parse_secret_key(&key_hex).unwrap_or_else(|e| die(&e)),
    )
    .unwrap_or_else(|e| die(&e));
    let out = serde_json::to_string_pretty(&manifest).unwrap();
    std::fs::write(manifest_path, out)
        .unwrap_or_else(|e| die(&format!("write {}: {e}", manifest_path.display())));
    println!("signed {}", manifest_path.display());
}

fn die(msg: &str) -> ! {
    eprintln!("nova-sign: {msg}");
    std::process::exit(1);
}
