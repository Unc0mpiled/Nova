# Native compilation

Nova's default CLI builds a standalone executable from the parsed syntax tree.
The backend emits Rust source for the program and a small dynamic-value runtime.
Rustc uses LLVM to produce native object code and links it into an executable.
There is no Nova bytecode dispatch in the generated program. The compiler also
requests an object file during the build and checks that both outputs exist.

## Backend decision

LLVM through rustc provides mature x86-64 optimization, a working Windows MSVC
target, Linux targets, and native object and linker integration. Reusing Rust's
ownership and standard library support makes the existing dynamic values and
checked arithmetic practical to maintain. The trade-off is a sizable bundled
compiler and a build-time dependency on that toolchain. Generated Rust is an
implementation detail.

Direct LLVM IR generation would provide finer control over code generation but
would require a separate LLVM distribution and a larger runtime ABI. Cranelift
offers fast compilation and object generation, with less optimization coverage
and more linking and runtime integration work for this project. A handwritten
machine-code emitter would also need instruction selection, ABI handling,
relocations and object writing.

## Usage

```powershell
nova build examples/hello.nova -o hello.exe
.\hello.exe
nova build examples/hello.nova --release
nova build examples/hello.nova --debug -o hello-debug.exe
nova run examples/hello.nova
nova --version
nova doctor
```

The default build mode is debug. Release uses LLVM optimization level 3. Debug
builds on Windows also write a PDB when one is produced. On Linux the default
output has no extension. The host's x86-64 toolchain determines the executable
format. Generated executables do not need Nova, Cargo or rustc to run.

## Implementation

- The existing lexer, parser and AST are shared with the legacy implementation.
- `src/native/lower.rs` resolves source imports, checks declaration and control
  flow structure, and emits Rust functions, branches, loops and calls.
- `src/native/support.rs` supplies values, calls, objects, module initialization,
  exceptions and source locations. `src/operations.rs` shares checked operations
  with the existing runtime.
- `src/native/toolchain.rs` invokes rustc, checks compilation and linking,
  copies the executable and cleans up temporary files.
- Runtime values carry their types, so reassignment can change type. Functions
  have local environments. Native source modules are compiled into the output
  and initialized on first import.

## Architecture audit

The previous CLI called `compiler::compile` and `Vm::run`. The compiler
emitted stack instructions in `bytecode.rs`, with jump targets for control
flow, function entry points, exception handlers and source locations. The VM
managed the value stack, call frames, loop frames, module cache and handlers.
The existing `value.rs` defines dynamic values and `stdlib.rs` registers
built-in modules. The Windows UI and platform modules have separate host
implementations. The native backend shares parsing, values, arithmetic and
portable library functions while replacing instruction dispatch with compiled
control flow and native calls.

The existing Roblox exporter remains available through `--target roblox`.
Windows packaging uses the PowerShell package and Inno Setup scripts. The
legacy VM and bytecode sources remain available through the feature flag for
regression testing and host API compatibility.

## Supported functionality and limits

The native path supports dynamic variables, arithmetic, strings, booleans,
conversion functions, functions and defaults, recursion, conditionals,
counted and conditional loops, iteration, loop control, lists, dictionaries,
index assignment, classes, bound methods, exceptions, and source imports.
Functions, collections and modules use runtime checks where types are dynamic.

The native standard library currently includes `Math`, `Time`, `String`,
`Collections`, `Files`, `Directories`, `Paths`, and `System`. Windows
also supports basic native `UI.window`, `UI.row`, `UI.column`,
`UI.container`, `UI.text`, and `UI.show`. The show call waits until the
window closes and then invokes the named `on_close` function, if supplied.
The native UI uses Windows controls. It does not yet implement the full
legacy widget, event, styling or layout API. Unsupported UI calls produce an
error. Other legacy modules are not yet available in native builds.
Imports of unsupported modules produce an error. Module source files are resolved during compilation, including imports
inside conditional code. The generated program does not load new Nova source
files at runtime. Imports are confined to the entry program's directory tree,
matching the legacy VM. Lambda capture shares the enclosing function's local
environment (assignments made after the lambda is created are visible to it),
matching the legacy VM. Full legacy parity has not been established.

The old bytecode compiler and VM remain behind the `legacy-vm` Cargo feature
for regression tests and API compatibility. Normal builds do not compile those
modules. A development build with this feature also exposes `nova legacy-run`
for programs that still require legacy modules. No native output uses the VM.

## Toolchain and distribution

Windows x64 release packaging stages rustc, its driver, standard libraries,
rust-lld and the required native libraries under `native-toolchain` next to
`nova.exe`. The compiler finds that directory automatically. Release machines
need the Windows x64 MSVC Rust target, Visual Studio C++ build tools and the
Windows SDK. The release operator must check the redistribution terms for the
Microsoft libraries included in the package. Rust license files are staged when
available.

For a source checkout, rustc on PATH is used. Set `NOVA_RUSTC` to an absolute
compiler path to select another toolchain. Linux can use a host rustc and
linker. Linux distribution packaging has not been implemented or verified.

```powershell
./packaging/build-installer.ps1
./packaging/package.ps1 -Version 0.1.1
```

## Verification

Run native executable tests with `cargo test --test native_backend`. Add
`--features legacy-vm` to compare the tested programs with the old VM.
The tests inspect PE or ELF headers, run the executable and compare output.
Legacy compiler, parser, class, import and VM regression targets require
`--features legacy-vm`.

Windows x64 verification used the staged toolchain and checked generated PE
headers and execution. Linux x64 native tests passed with ELF execution and
legacy VM comparisons. The selected Windows legacy lexer, parser, compiler,
class, import, runtime, value and VM regression targets also passed. The
complete installer/update cycle remains unverified.

## Changed files

New files include `src/native/`, `src/operations.rs`, `src/portable.rs`,
`src/portable_ext.rs`, `tests/native_backend.rs`,
`packaging/stage-native-toolchain.ps1` and this document. The CLI, Cargo
features, library module declarations, parser test gating, shared runtime and
standard-library modules, README, installer and packaging scripts changed.
No existing files were deleted for this implementation.

Changed files are `Cargo.toml`, `README.md`, `.github/workflows/ci.yml`,
`installer/Nova.iss`, `packaging/build-installer.ps1`,
`packaging/package.ps1`, `src/lib.rs`, `src/main.rs`, `src/parser.rs`,
`src/runtime.rs`, `src/stdlib.rs`, `src/stdlib_ext.rs` and `src/ui/backend.rs`.

## Adding a Native Standard-Library Module

Native standard-library support is not a single registration point. A module is
only reachable through the generated native program when all of these paths are
updated:

1. Implement the shared behaviour in `src/portable.rs` or
   `src/portable_ext.rs`. Code embedded in generated native programs must not
   depend on external crates such as `serde_json`; use the standard library or
   a small self-contained implementation.
2. Update `src/stdlib/mod.rs` so the legacy VM dispatch calls the same shared
   implementation. Avoid maintaining separate VM and native logic.
3. Add the module to the runtime dispatch in `src/native/support.rs`:
   - the `invoke` match arm for `Value::NativeFunction`, and
   - the `builtin_module` allowlist used by `rt::module` and `rt::member`.
4. Add the module to the lowering allowlists in `src/native/lower.rs`:
   - imported module validation,
   - dotted module-call validation, and
   - the `builtin_members` generation loop.
5. Add native-versus-VM parity tests. `tests/json_parity.rs` is the reference
   pattern: build and run the same Nova source through the native compiler,
   compare stdout byte-for-byte, and compare against the legacy VM when the
   `legacy-vm` feature is enabled.

Skipping the lowering entries can fail at compile time with "not available in
native builds"; skipping `builtin_module` can fail at runtime with
"ImportError: module ... not found", even though the runtime dispatch arm
already exists.
