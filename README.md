# Nova

Nova is a dynamically typed, indentation-based programming language implemented
in Rust. Its primary execution path lowers Nova source to native machine code
using LLVM through the bundled Rust compiler. Nova keeps its own syntax and loop design; it is not a
Python implementation.

## Project status

Nova is an early development project, not yet a stable release. Cargo currently
labels the package `0.1.0`; the language specification's `0.2` label is a design
document revision, not a released package version. The native backend supports
the core language and a subset of built-in modules. The bytecode VM remains an
opt-in regression reference. See [native compiler status](docs/native-compiler.md)
for supported features and limitations. Windows installer and update packaging scripts are present,
but the checked-in `dist/` artifacts can be stale and official updates require
release signing and endpoint configuration. Native extensions are not
implemented.

## Build and run

Building from source requires Rust and Cargo 1.88 or newer. Installed Windows
releases include the native compilation toolchain.

```text
cargo build
cargo run -- build examples/hello.nova --release
cargo run -- run examples/hello.nova
cargo test --features legacy-vm --test native_backend
```

Use `nova build examples/hello.nova -o hello.exe` to produce `hello.exe` on
Windows, then run `./hello.exe`. Use `nova run examples/hello.nova` to
compile and execute immediately.
The CLI accepts a source file path directly, including paths with spaces. Each
program must end with exactly one top-level `stop` statement.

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
it. Functions do not capture global variables or module bindings; import a
module inside a function when it is used there.

## Development and distribution

Run `cargo test --features legacy-vm --test native_backend` for native
comparisons with the legacy VM. Legacy regression targets are opt-in.
GitHub Actions runs formatting, tests, Clippy, and
builds on Windows and Linux.

The Windows installer can be built with `packaging/build-installer.ps1` and
Inno Setup 6. `packaging/package.ps1` creates update packages and manifests;
stable packages require a real package URL and Ed25519 signing key. The
installer and updater scripts are available, but a release is not ready until
the generated artifacts are verified and signing and update endpoint settings
are configured. See [the release guide](docs/releasing.md). Rust hosts can
register module values through the VM API; native extensions remain future
work.
