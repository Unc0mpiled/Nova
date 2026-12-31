# Nova

Nova is a dynamically typed, indentation-based programming language implemented
in Rust. Its primary execution path lowers Nova source to native machine code
using LLVM through the bundled Rust compiler. Nova keeps its own syntax and loop design; it is not a
Python implementation.

## Project status

Nova is an early development project, not yet a stable release. Cargo currently
labels the package `0.1.2`; the language specification's `0.2` label is a design
document revision, not a released package version. The native backend supports
the core language and a subset of built-in modules. The bytecode VM remains an
opt-in regression reference. See [native compiler status](docs/native-compiler.md)
for supported features and limitations. Windows installer and update packaging
scripts are present, but the checked-in `dist/` artifacts can be stale.
Native extensions are not implemented.

## Build and run

Building from source requires Rust and Cargo 1.85 or newer (edition 2024).
Installed Windows releases include the native compilation toolchain.

```text
cargo build
cargo run -- build examples/hello.nova --release
cargo run -- run examples/hello.nova
cargo test
cargo test --features legacy-vm
```

Use `nova build examples/hello.nova -o hello.exe` to produce `hello.exe` on
Windows, then run `./hello.exe`. Use `nova run examples/hello.nova` to
compile and execute immediately.
The CLI accepts a source file path directly, including paths with spaces. Each
program must end with exactly one top-level `stop` statement.

## Version and update commands

`nova` reports its version from `Cargo.toml` (the single source of truth), so
the executable, the installer, and release metadata always agree.

```text
nova --version      # Nova 0.1.1 (x86_64-pc-windows-msvc, release)
nova --about        # version, build target, profile, install dir, update source
```

### Checking for updates

Nova checks for updates against the public GitHub Releases API for
[Unc0mpiled/Nova](https://github.com/Unc0mpiled/Nova). No GitHub account is
required. Drafts and prereleases are ignored by default, and an older or equal
release is never offered as an update.

```text
nova --check-update   # report whether an update is available (no download)
nova --update         # check and offer to install the latest stable update
nova --update --yes   # install without interactive confirmation
```

When an update is available, Nova shows the installed version, the available
version, the release date, brief release notes, and the download size. The
update package is downloaded from the release asset, verified against the
release-provided SHA-256 checksum (`SHA256SUMS`), staged, and installed with
backup and rollback. The running `nova.exe` is never overwritten in place; the
separate `nova-updater.exe` helper performs the swap after the current process
exits. User configuration and data are preserved.

## Implemented language features

- Dynamic variables; `Int`, `Float`, `String`, `Bool`, `List`, and `Dictionary`
  values.
- Arithmetic, comparisons, short-circuit `and` / `or`, and `not`.
- `if` / `elif` / `else`, Nova's `loop` and `loop.repeat` forms, delays, loop
  limits, `break`, and `continue`.
- `for item in iterable` for lists, dictionaries (keys), and strings.
- Top-level functions, local scopes, recursion, default parameters,
  zero/one/multiple returns, and multiple-value unpacking.
- **Classes and objects**: class declarations, instantiation, `init`
  constructors, instance attributes and methods, automatic method binding,
  `self` behavior, class attributes, attribute assignment and mutation, and
  independent instances.
- Nested list and dictionary indexing, assignment, and compound assignment.
- `int()`, `float()`, `str()`, and `bool()` conversions.
- Built-in `Math`, `Time`, `String`, and `Collections` modules imported with
  Nova's `get` syntax.
- The legacy VM also supports an experimental Windows `UI` module. Native
  builds currently support `Math`, `Time`, `String`, `Collections`,
  `Files`, `Directories`, `Paths`, and `System`.
- Source modules with nested paths, selective imports, aliases, caching, and
  circular-import diagnostics.

See [the syntax reference](docs/syntax.md),
[language specification](docs/language_specification.md), and
[standard library reference](docs/standard_library.md).

## Supported systems and UI requirement

The core language is intended to build on Windows and Linux; CI checks both.
The desktop UI backend is currently Windows-only and requires the Microsoft
Edge WebView2 Evergreen Runtime. The renderer uses the runtime bundled in Nova,
so Node.js and npm are not needed. See [the UI guide](docs/ui.md).

List indexes are zero-based, nonnegative, and must reference existing elements.
Reading a missing dictionary key is an error; assigning a missing key creates
it. Functions read the top-level variables and imports of the module in which
they are defined; they never see another module's variables unless passed as
arguments or reached through a module reference. Assigning a variable inside a
function creates or updates a function-local binding (it does not change
module-level state). Lambdas capture the enclosing function's local scope by
shared reference, so later assignments in the enclosing function are visible.

## Development and distribution

`cargo test` runs the default (native) test suite. `cargo test --features
legacy-vm` additionally compiles and tests the legacy VM, including the
native-versus-VM comparison tests. GitHub Actions runs formatting, both test
configurations, Clippy, and builds on Windows and Linux.

The Windows installer can be built with `packaging/build-installer.ps1` and
Inno Setup 6. `packaging/package.ps1` creates the Windows x64 zip and
`SHA256SUMS`; releases are published on GitHub with those assets. The
installer and updater scripts are available. See [the release guide](docs/releasing.md). Rust hosts can
register module values through the VM API; native extensions remain future
work.

## Installation on Windows

Nova installs per-user to `%LOCALAPPDATA%\Programs\Nova` and adds that
directory to the current user's PATH (not the machine-wide PATH), without
duplicating existing entries. After installation, open a new PowerShell window
and run `nova`, `nova --version`, `nova --check-update`, or `nova --update`.
Nova works regardless of the current working directory.

Supported Windows architecture: x64. See [the Windows install guide]
(docs/install-windows.md) and [the release guide](docs/releasing.md) for
details, including how to build and sign the installer and how the automatic
updater verifies release artifacts.

## Troubleshooting

- **`nova` not found after install** — open a new PowerShell window so the
  updated user PATH is loaded, and confirm `%LOCALAPPDATA%\Programs\Nova` is on
  the PATH.
- **`nova --check-update` fails** — Nova could not reach the GitHub Releases
  API (network, proxy, or rate limit). The error message explains the cause;
  no update is installed.
- **No update offered** — the latest stable release is not newer than the
  installed version (drafts and prereleases are ignored).
- **Update failed / rolled back** — the downloaded package failed SHA-256
  verification or the new `nova.exe` did not pass `--version` verification;
  the previous installation is restored. Check disk space and permissions.

