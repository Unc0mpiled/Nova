# Nova — Architectural Assessment (pre-distribution)

This document records the pre-implementation audit of the repository so the
distribution system is built on an accurate understanding of the codebase.

## 1. What this is

Nova is a Rust-hosted programming language: a lexer → parser → compiler (to
bytecode) → VM (`src/vm.rs`), with a large standard library split across
`src/stdlib*.rs` and a Windows API layer (`src/stdlib_windows/`, one module per
Win32 area). There is also an optional Roblox/ Luau exporter (`src/roblox.rs`)
and a webview UI model (`src/ui.rs`, `src/ui/`).

## 2. Entry point & CLI (`src/main.rs`)

- Single `main` that dispatches: `nova <file.nova>` (run) and
  `nova build <file> --target roblox -o <out>` (Roblox exporter).
- No `--version`, `--help`, `run`, `doctor`, or `update` subcommands yet.
- Program arguments are **not** exposed to the language today (only the CLI
  reads argv); there is no argv builtin.
- Errors print to stderr and exit 1 on failure; success exits 0. There is no
  distinct usage-error code.

## 3. Runtime & standard library

- The VM is bytecode-based (`src/bytecode.rs`, `src/compiler.rs`,
  `src/lexer.rs`, `src/parser.rs`, `src/vm.rs`).
- The standard library is **embedded in the binary** as builtin module
  dictionaries (`stdlib::builtin_modules()` in `src/stdlib.rs`). There is no
  external `stdlib/` directory read at runtime — the empty `stdlib/` folder is
  not used by the executable. The only runtime file the CLI reads is the
  user's `.nova` source (`fs::read_to_string` in `main.rs`).
- Consequence: the interpreter is effectively a single self-contained
  `nova.exe`; nothing external (stdlib/resources) must be shipped beside it for
  program execution. UI assets are embedded in the binary (no `include_dir`
  usage found; `src/ui/` is empty).

## 4. Windows API layer

- `src/stdlib_windows.rs` dispatches to submodules: `Process`, `Inject`,
  `Thread`, `Memory`, `Library`, `Native`, `System`, `Token`, `Clipboard`,
  `Window`, `Registry` (11 namespaces, ~257 functions). These operate on
  arbitrary openable processes (memory read/write, DLL/shellcode injection,
  threads/registers, windows, registry) with normal Win32 access rules.

## 5. Dependencies & licenses (from `Cargo.toml`)

Direct: `libc`, `serde_json`, `sha2`, `reqwest` (blocking/rustls, no default
tls), `image` (png/jpeg/webp/bmp), `zip` (deflate); Windows-only: `tao`,
`wry` (WebView2-based UI). A SHA-256 crate (`sha2`) and HTTP client
(`reqwest`) are already present — reusable by the updater. A digital-signature
crate was **not** present and will be added (`ed25519-dalek`) for release
signing/verification. Licenses are mostly MIT/Apache-2.0 (dual) with a few
BSD/other; a third-party notices file will be generated for the distribution.

## 6. Version & build

- Version is `0.1.0` in `Cargo.toml`. No build script, no centralized version
  consumed by installer/updater/manifest. No release pipeline, no installer,
  no updater. CI (`.github/workflows/ci.yml`) runs fmt/test/clippy/build on
  Ubuntu+Windows only.
- No hardcoded developer machine paths were found in `src`.

## 7. What a clean Windows install needs

- `nova.exe` (self-contained: compiler + VM + embedded stdlib + embedded UI).
- The MSVC runtime (Rust Windows builds link the C++ runtime dynamically by
  default; we will statically link the CRT where possible and otherwise package
 /require the VC++ redistributable).
- For the optional UI: the WebView2 Runtime (an OS/website component; detect,
  do not bundle).
- Nothing else — stdlib is embedded.

## 8. Design implications for distribution

- Standalone `nova.exe` is achievable today; packaging = binary + licenses +
  updater config + installer. No stdlib folder required (but one may be
  shipped for transparency/diagnostics; it is not read at runtime).
- The updater needs: a versioned manifest, SHA-256 (have `sha2`), an
  ed25519 signature (add `ed25519-dalek`), download (`reqwest` present), and
  staged replacement/rollback. Replacement of a running `nova.exe` requires a
  separate helper process (`nova-updater.exe`) or a pending-file strategy.
- Release signing uses an offline private key (never shipped) and an embedded
  public verification key in the updater. Authenticode (publisher) signing is
  distinct and requires an OV/EV certificate (not assumed available).

## 9. Preservation constraints

- Keep language syntax/behavior and all existing examples/tests intact
  (loop syntax `loop:`/`loop.repeat`, the Windows API, etc.).
- Do not rewrite the compiler/VM unnecessarily; add CLI/updater/packaging
  around the existing runtime.
