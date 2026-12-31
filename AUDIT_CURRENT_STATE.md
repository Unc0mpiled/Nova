# Nova — Current State Audit

**Date:** 2026-12-31
**Repository:** https://github.com/Unc0mpiled/Nova (local working tree: commit `57e33a6`,
plus uncommitted working changes from the version/updater refactor)
**Environment:** Windows x64, Rust/Cargo 1.101.0 (stable), PowerShell 5.1
**Method:** every source file under `src/`, all 15 Rust test targets, all tracked
docs, examples, installer/packaging scripts and workflows were read. Builds and
test targets were executed, CLI smoke tests and example programs were run, and
timings were measured. No source code was modified for this audit.

Legend used below:
- **Implemented** — code exists and is covered by at least one passing automated test.
- **Implemented, untested** — code exists, no automated test exercises its behaviour.
- **Partial** — works for a subset; documented limits or missing pieces.
- **VM-only** — only reachable through the `legacy-vm` feature build.
- **Native-only** — only in the default (native) build.
- **Missing** — not present.

---

## 1. Repository architecture

### 1.1 Tree (tracked files, 144 files)

| Area | Contents |
|---|---|
| Root | `Cargo.toml`, `Cargo.lock`, `build.rs`, `README.md`, `LICENSE`, `LANGUAGE_AUDIT.md` |
| `src/` | 39 `.rs` files (approx. 33,400 lines incl. embedded UI frontend) |
| `src/native/` | Native backend: `lower.rs` (generator), `support.rs` (embedded runtime), `toolchain.rs` (rustc), `ui.rs` (Win32 controls), `mod.rs` |
| `src/stdlib_windows/` | 11 Win32 submodules + `call_table.rs` (dispatch string table) |
| `src/ui/` | Legacy WebView2 UI host (`backend.rs`) and embedded frontend (`frontend/app.js`, `index.html`, `style.css`) |
| `tests/` | 15 `.rs` test files + legacy PowerShell scripts (`diag*.ps1`, `build_*.ps1`, `e2e_update.ps1`, `installer_verify.ps1`, `cleanup_assoc.ps1`) |
| `docs/` | 9 markdown docs (several stale — see §9.4) |
| `examples/` | 26 `.nova` examples (core, exceptions, UI, Windows, Roblox-hostile, Memory, Process) |
| `packaging/` | `package.ps1`, `build-installer.ps1`, `stage-native-toolchain.ps1` |
| `installer/` | `Nova.iss` (Inno Setup), `Install-Nova.ps1` (message-only stub) |
| `.github/workflows/` | `ci.yml`, `dev.yml`, `release.yml` |

Artifacts present but not source: `src/parser.rs.backup` (tracked), `dist/` (gitignored),
`ui.nova` (tracked), `hello.nova` (gitignored).

### 1.2 Key source files

| File | Lines | Role |
|---|---:|---|
| `src/lexer.rs` | ~700 | Indentation-aware lexer (`Indent`/`Dedent`), f-strings, escapes |
| `src/parser.rs` | ~1500 | Recursive-descent parser, operator precedence, blocks |
| `src/ast.rs` / `src/tokens.rs` | ~350 | AST + token kinds |
| `src/value.rs` | ~700 | Dynamic `Value` enum (Int, Float, String, Bool, List, Dictionary, NativeFunction, SourceFunction, ModuleReference, ClassReference, Closure, Instance, BoundMethod, MemoryHandle, ProcessHandle, UiWindow, UiComponent, Iterators, None) |
| `src/operations.rs` | ~600 | Checked arithmetic/indexing shared by native lowering and the VM |
| `src/portable.rs` / `src/portable_ext.rs` | ~700 | Platform-neutral stdlib implementations (Math/Time/String/Collections/Files/Directories/Paths/System) used by **both** backends |
| `src/native/lower.rs` | ~890 | AST → Rust source (standalone program + embedded runtime) |
| `src/native/support.rs` | ~900 | Embedded generated-program runtime: `Env`, errors, calls, classes, modules, exceptions, closures, builtins |
| `src/native/toolchain.rs` | ~150 | rustc invocation, debug/release flags, output copy |
| `src/bytecode.rs` + `src/compiler.rs` | ~1400 | VM instruction set + bytecode compiler (`legacy-vm`) |
| `src/vm.rs` | ~3300 | Stack VM, call frames, closures, exception handlers, module cache, import enforcement (`legacy-vm`) |
| `src/stdlib.rs` | ~800 | Builtin module registry + call dispatch (all modules, all builds) |
| `src/stdlib_windows/` | ~2600+ | Win32 FFI, memory, process, thread, registry, window, library, native, clipboard |
| `src/stdlib_extra.rs` | ~1200 | Random, Crypto, CSV, Logging, DateTime, Process/Program, HTTP, Network |
| `src/stdlib_media.rs` | ~450 | Archive (zip), Image (image crate) |
| `src/stdlib_memory.rs` + `stdlib_process_memory.rs` | ~1400 | Nova-managed allocator + cross-process memory |
| `src/stdlib_automation.rs`, `src/stdlib_draw.rs` | ~350 | Mouse/keyboard input, UI draw command buffer |
| `src/ui.rs` + `src/ui/backend.rs` | ~2000 | Legacy Windows-only WebView2 UI model + host |
| `src/roblox.rs` | ~600 | Roblox Luau exporter (UI subset) |
| `src/updater.rs` | ~330 | Zip extraction, install/rollback, `default_install_dir` |
| `src/github_release.rs` | ~350 | GitHub Releases API client, checksum verification |
| `src/version.rs` | ~130 | VERSION/TARGET_TRIPLE/PROFILE, version comparison |
| `src/main.rs` | ~520 | CLI dispatch, doctor, update flows, error formatting |

### 1.3 Two execution paths

**Native (default; `[features] default = []`)** — `src/main.rs` → `native::build`:

```
.nova source ──► lexer ──► parser ──► AST ──► native::lower::generate
                                                     │
                     generated standalone .rs (program + embedded runtime)
                                                     │
                                        native::toolchain → rustc (LLVM)
                                                     ▼
                                            native executable (no Nova dependency)
```

`lower::emit()` (src/native/lower.rs:~780-870) splices verbatim copies of
`tokens.rs`, `ast.rs`, `value.rs`, `operations.rs`, `portable.rs`,
`portable_ext.rs`, `native/ui.rs` and `native/support.rs` into the generated
Rust crate, then generates module initializers, symbol/method/class tables,
`dispatch()`, `builtin_member()` and `main()`. The result is compiled by the host
`rustc` (bundled `native-toolchain/` next to `nova.exe` in installed builds, or
`NOVA_RUSTC`, or `rustc` on PATH — src/native/toolchain.rs:35-51). Debug default;
`--release` sets `opt-level=3` (toolchain.rs:94-97).

**Legacy VM (`--features legacy-vm`)** — `lexer → parser → compiler::compile →
bytecode → Vm::run`. `pub mod compiler/bytecode/vm/ui` are gated on the feature
(src/lib.rs:2-30). A legacy-vm build also exposes `nova legacy-run <file>`
(src/main.rs).

**Important:** the default build does **not** compile the VM, bytecode compiler
or legacy UI. The VM depends on `tao`/`wry` (Windows-only optional deps), so the
legacy path is effectively Windows + WebView2 for UI.

### 1.4 Dependencies (`Cargo.toml`)

| Crate | Use |
|---|---|
| `serde`, `serde_json` | GitHub API parsing, JSON module |
| `reqwest` (blocking, rustls) | GitHub Releases API, `HTTP` module |
| `sha2`, `hex` | checksums (`Crypto`, updater verification) |
| `zip` | package extraction, `Archive` module |
| `image` 0.25.9 (png/jpeg/webp/bmp) | `Image` module, UI image validation |
| `libc` | FFI helpers |
| `tao` 0.37, `wry` 0.57 (Windows only, optional) | legacy WebView2 UI (`legacy-vm`) |
| No dev-dependencies | tests use std + local mock TCP servers |

Version is `0.1.1` (Cargo.toml), `edition = 2024`, `rust-version = "1.85"`.
`build.rs` exports `NOVA_VERSION` and `NOVA_TARGET_TRIPLE` (build.rs:9-15).

### 1.5 How components interact

- Parsing/lexing is shared by both backends and by `roblox.rs`.
- `operations.rs` is the single source of truth for arithmetic/index semantics
  (native embeds it; VM uses it directly through `runtime.rs` re-exports).
- `portable.rs`/`portable_ext.rs` are shared by native (copied into the
  generated file) and legacy VM (`stdlib.rs` calls them).
- `stdlib.rs::builtin_modules()` is the registry for both: the native generator
  emits only the 9 natively supported modules as `builtin_member` arms; the VM
  uses the full registry.
- `update` path: `main.rs` → `github_release.rs` → `updater.rs` (extract,
  verify, apply) → optionally `nova-updater.exe` helper (`src/bin/nova-updater.rs`).

---

## 2. Language features

| Feature | Status | Evidence / limits |
|---|---|---|
| Dynamic variables (assignment defines/reassigns, retyping allowed) | Implemented, tested | `tests/value_tests.rs`, `runtime_tests.rs`, `vm_tests.rs`; `Expression::Variable`/`Statement::Variable` |
| Constants (`const`) | **Missing** | no token/keyword; not in language |
| Data types | Implemented, tested | Int (i64), Float (f64), String, Bool, List, Dictionary, `none` (`Expression::None`), functions, classes/instances |
| Integer overflow/divide-by-zero/finite checks | Implemented, tested | `operations.rs`; `add/sub/mul` error on overflow; division by zero errors; non-finite floats rejected (docs/types.md matches) |
| Mixed Int/Float arithmetic | Implemented, tested | Int+Float → Float |
| Operators | Implemented, tested | `+ - * / % **` (Power is `**`), unary `-`, `not`, comparisons `== != < <= > >=`, `and`/`or` short-circuit. `^` is **not** power (lexer remaps: `**` → `Power`). `syntax.md` incorrectly says `%`/`**` are not source operators |
| Precedence | Implemented, tested | `or`(1) < `and`(2) < comparisons(3) < `+ -`(4) < `* / %`(5) < `**`(6) (parser.rs:784-805). Power is right-associative, `-2 ** 2 == -(2**2)` (parser.rs:715) |
| if / elif / else | Implemented, tested | parser.rs, vm_tests, native_backend |
| Loops | Implemented, tested | `loop:` (infinite), `loop.repeat cond` with optional `; max, delay` settings, `break`, `continue`; parser.rs:256-298 |
| `for x in iterable` | Implemented, tested | list/dict (keys)/string/range iterators (`Value::*Iterator`); parser.rs `parse_for_in` |
| Functions | Implemented, tested | top-level only (declared at top level, compiled after `stop`); default parameter values; local scope; recursion; zero/one/multiple returns and unpacking; duplicate parameter/function errors |
| Closures / lambdas | Implemented, tested | `lambda x: expr`; native captures are **snapshots** of the local env (docs/native-compiler.md: "Lambda captures are snapshots"); VM closures share a captured `Arc<Mutex<HashMap>>` |
| Function scope semantics | Implemented (unusual) | Functions cannot read main-module globals (test in vm.rs:2792; verified natively: "Undefined variable 'x'"). However functions defined in an imported source module **can** read that module's variables (`module_state` case in native_backend tests). Spec claims globals/module bindings never pass into a function — inconsistent with the imported-module behaviour |
| Classes and objects | Implemented, tested | `class`, methods, `init`, instance attrs, class attrs (constants only), bound methods, `self`-by-convention; no inheritance/metaclasses/decorators |
| Collections | Implemented, tested | `[...]`, `{...}`, nested index get/set, compound index assignment, `Collections` API; list indexes must be non-negative existing ints; missing dict read errors, write creates |
| Strings | Implemented, tested | escapes, f-strings (`FString` lexer token parsed by `parse_f_string`), `+` concatenation, `String` module, char-based `len`/`find` (byte vs char index needs care: `String.find` returns byte index, see portable.rs:172-188) |
| Imports and modules | Implemented, tested | `get Module`, `get Module.item`, `from Module get a, b as c`; nested dotted paths → directories; run-once caching; circular import error; VM rejects imports resolving outside the entry project dir (vm.rs:1047-1092); native does not check project containment (see AUDIT_BUGS) |
| Exception handling | Implemented, tested | `try` / `catch [category] [as name]` / `finally` / `raise value [category?]`; categories exist; native and VM both tested |
| Memory management | Automatic (Rust-owned) | No manual memory management in language for ordinary values; `Memory` module exposes Nova-managed allocator (VM-only) |
| Recursion | Implemented, tested | `native_backend` factorial case; VM tests |
| Stop requirement | Implemented | Every program must end with exactly one top-level `stop` (compiler.rs:47; native lower parse guard; parser rejects statements after `stop`) |
| Program arguments | Implemented, tested | `System.args()`; native test in native_backend |
| Type aliases / generics / static types | **Missing** | dynamic only |
| `switch/match`, ternary, bitwise ops, `while` keyword | **Missing** | no tokens; `loop.repeat <cond>` is the conditional loop |
| Concurrency in language | **Missing** | only `Windows.Thread` (VM-only Win32 threads) |
| Modules from packages/dirs outside entry | Not supported by VM (root confinement) | native differs, see AUDIT_BUGS |

Other evidence: all 26 examples were inspected; 10 core/exception examples were
executed through the release binary (`nova run`) and exited 0.

---

## 3. Native compiler

### 3.1 Pipeline (verified from source)
- **Parsing** — shared `lexer.rs`/`parser.rs`; `native/lower.rs::parse()` requires
  exactly one top-level trailing `stop` and reports file-qualified errors.
- **Name/declaration checking** — duplicates: functions/classes declared twice →
  error "Duplicate declaration" (lower.rs:660-668), duplicate imported names →
  "duplicate imported name"; class attributes must be literal constants
  (lower.rs:684-700); `return` outside function, `stop` placement, `break`/
  `continue` outside loop guarded. Lambdas must be compiled after user code.
- **Lowering** — `Lower` emits Rust functions per Nova function/method/lambda
  into `dispatch(ns, name, args, captured)`; `symbols` table maps module-level
  names; top-level code becomes `initialize(ns) -> Env`; module imports are
  resolved at compile time (`lower.rs::load`) into `module_id` map.
- **Generated code** — standalone Rust program embedding the runtime sources
  (see §1.3). No runtime source loading; imports inside conditionals are still
  resolved at compile time.
- **LLVM / rustc** — `native/toolchain.rs`: locates bundled `rustc` first
  (`native-toolchain/`), then `NOVA_RUSTC`, then PATH; compiles with the host
  toolchain to debug (`opt-level=0`) or `--release` (`opt-level=3`), also
  requests an object file and checks both outputs; copies the executable and
  cleans up temp files.
- **Debug/release** — `nova build ... [--debug|--release]`; default debug;
  Windows PDB produced in debug; default output name `nova`/`nova.exe`.
- **Platform** — host toolchain; CI builds on Ubuntu and Windows. Windows x64 is
  the packaged platform; Linux packaging is not implemented or verified
  (docs/native-compiler.md).

### 3.2 What the native compiler supports
From the match arms in `lower.rs:345-590` and `lower.rs:184-324` every AST
statement and expression kind is handled: variables, assignment, index/member
assignment, unpack assignment, expression statements, `if/elif/else`, `loop`,
`for in`, `break`/`continue`, `return`, `raise`, `try/catch/finally`, imports,
`stop`, functions, classes, lambdas.

### 3.3 What the native compiler **cannot** compile
1. **Any stdlib module other than the 9 supported ones** — `lower.rs:127-141`
   rejects imports of builtin modules not in {Math, Time, String, Collections,
   Files, Directories, Paths, System, UI} with
   "standard library module '{name}' is not available in native builds."
   This includes the VM-only modules: `JSON`, `Random`, `Crypto`, `CSV`,
   `Logging`, `DateTime`, `Process`, `Program`, `HTTP`, `Network`, `Archive`,
   `Image`, `Memory`, `Automation`, `Draw`, `Windows`.
2. **UI beyond the 5 basic calls** — native `UI` exists only as `window`, `row`,
   `column`, `container`, `text`, `show` (`native/ui.rs:44-125`); any other
   `UI.*` call fails at **runtime** with "{name} is not supported by the native
   UI backend", not at compile time.
3. **Native UI is Windows-only** — non-Windows returns "Native UI requires
   Windows." (native/ui.rs:44-48, 137-142).
4. **Programs that do not end with a single top-level `stop`**.
5. **Class attributes that are not literals**.
6. **Dynamic source loading / `eval`-like features** — imports fixed at compile
   time.
7. **Modules that don't resolve to a `.nova` file at build time**.

### 3.4 Error handling
Errors carry `Fault { message, category, location }`; runtime faults print
`Nova error: <message>` and `at <path>:<line>:<col>`; exit code 1
(main.rs, native_backend tests). Compile errors include the source path.

### 3.5 Optimization opportunities
- One `rustc` invocation per `nova run` (≈7–8 s for hello — measured, §9).
- Generated program embeds the entire runtime + UI source; release binary of
  the compiler is 4.3 MB; hello output is 419 KB (debug profile default).
- `--release` only sets `opt-level=3`; no LTO/codegen-units tuning for
  generated programs.
- No caching of compiled modules or incremental compilation for `nova run`.

---

## 4. Legacy VM

- Gated behind `--features legacy-vm` (lib.rs:2-30): `bytecode.rs`,
  `compiler.rs`, `vm.rs`, `ui.rs`.
- Complete type/instruction set including `TryBegin`, `TryEnd`, `Raise`,
  `FinallyEnd`, `Loop*`, `ForIn*`, function/class definition, closures, module
  cache, per-path module caching and project-root import confinement
  (vm.rs:1047-1123).
- `legacy-run` CLI is only present in legacy-vm builds.
- **What exists only in the VM path:**
  - Full legacy UI (25+ functions, WebView2, events, styling, images), Windows-only.
  - `Windows.*` (11 namespaces; `call_table.rs` contains 243 dispatch arms)
  - `Memory` (Nova allocator + process memory: ~48 functions), plus extended
    process memory (`stdlib_process_memory.rs`).
  - `Automation`, `Draw`, `JSON`, `Random`, `Crypto`, `CSV`, `Logging`,
    `DateTime`, `Process`, `Program`, `HTTP`, `Network`, `Archive`, `Image`.
  - Custom host module registration via the VM API (`register_module`; README).
- **Shared:** lexer, parser, AST, values, `operations.rs`, `portable*.rs`
  standard library functions, files/dirs/paths/system semantics, and all
  language constructs listed in §2.
- **Behavioral differences found:**
  1. Import path confinement exists in VM (`resolve_source_path`, vm.rs:1047)
     but the native loader (`lower.rs::load`) does not verify that the
     canonical target stays under the entry directory. Module syntax can't
     contain `..`, so this matters mainly for symlinks.
  2. `JSON` is portable (serde_json) yet only registered for VM; native rejects
     importing it.
  3. UI: legacy host vs minimal native Win32 static-label window.
  4. Closures: VM shares captured env (`Arc<Mutex<HashMap>>`), native snapshots it.
  5. `Try/catch` stack reset semantics documented in vm.rs differ in how
     loops/finally interact; native reuses `operations.rs` but its own
     exception plumbing (`support.rs`).
- **Is the VM still useful?** Yes, as the only complete (stdlib-parity) runtime,
  and as a regression reference: `tests/native_backend.rs` compares native
  output to VM output when built with `--features legacy-vm` (this was executed
  and passes).

---

## 5. Standard library

### 5.1 Module inventory (from `stdlib.rs::builtin_modules()`, lines 78–375)

| Module | Exports (count) | Native support | Platform / notes | Automated behaviour tests |
|---|---|---|---|---|
| `Math` | pi, e, tau, abs, sqrt, sin, cos, tan, floor, ceil, round, min, max, pow (15) | Yes | portable | 16 calls in stdlib_tests + native |
| `Time` | now, unix, sleep, sleep_ms (4) | Yes | portable | 6 |
| `String` | upper, lower, trim, contains, starts_with, ends_with, find, count, replace, split, join, lines (12) | Yes | portable; `find` returns byte index (portable.rs:172) | 7 |
| `Collections` | len, contains, keys, values, get, first, last, index_of, append, insert, remove_at, reverse (12) | Yes | portable | 5 |
| `Files` | read, read_bytes, read_lines, write, append, write_bytes, exists, size, extension, name, parent, is_file, info, copy, move, rename, delete, create (18) | Yes | portable_ext (shared) | 11 |
| `Directories` | create, create_all, delete, delete_all, exists, list, current, change, info (9) | Yes | portable_ext | 3 |
| `Paths` | join, normalize, absolute, relative, extension, filename, parent, exists (8) | Yes | portable_ext | 4 |
| `System` | os, architecture, username, hostname, current_directory, executable_path, home_directory, temporary_directory, environment, set_environment, available_parallelism, args (12) | Yes | portable_ext | tested indirectly (args in native_backend, plus files test) |
| `JSON` | parse, stringify, read, write (4) | **No** (VM-only) | serde_json; no platform dependency | 2 (`stdlib_tests.rs:1193+`) |
| `Random` | integer, float, boolean, choice, shuffle, seed (6) | No | xorshift PRNG (`stdlib_extra.rs:69-75`) | 0 (registration only) |
| `Crypto` | sha256, sha512, hmac_sha256, random_bytes (4) | No | sha2 crate | 0 |
| `CSV` | parse, stringify, read, write (4) | No | `stdlib_extra.rs` | 0 |
| `Logging` | info, warning, error (3) | No | stderr/stdout | 0 |
| `DateTime` | now, today, parse, format (4) | No | `stdlib_extra.rs` | 0 |
| `Process` | list, find, info, exists, start, is_running, pid, pids, open, close, memory_info, inject_dll, kill, suspend, resume (15) | No | Windows-first; 23 behaviour tests | 23 |
| `Program` | list, find, info, exists (4) | No | aliases Process discovery | 0 |
| `HTTP` | get, post, download (3) | No | reqwest blocking, 30 s timeout, http/https only | 0 |
| `Network` | resolve (1) | No | DNS via ToSocketAddrs | 0 |
| `Archive` | list, extract, create (3) | No | zip crate | 0 |
| `Image` | load, width, height, dimensions, resize, crop, rotate, flip, convert, pixel (10) | No | image crate (png/jpeg/webp/bmp) | 0 |
| `Automation` | click, move, position, key_press, type_text, scroll (6) | No | Windows-only; non-Windows returns error | 3 (argument validation) |
| `Draw` | rectangle, circle, line, clear, commands (5) | No | command buffer for UI canvas | 2 |
| `Memory` | allocator + typed read/write family (~48) | No | Nova-managed allocator | 10 (memory_tests) |
| `UI` | window, open_url, text, button, input, dropdown, checkbox, slider, image, column, row, container, show, close, value, set_text, set_label, set_value, set_visible, set_enabled, set_style, set_options, remove, theme, canvas (25) | **Partial** (window/row/column/container/text/show only) | legacy WebView2 (Windows-only); native Win32 minimal | 4 (legacy model) |
| `Windows` (nested namespaces: Memory, Process, Inject, Thread, System, Token, Library, Native, Registry, Window, Clipboard) | ~230 functions (`call_table.rs`: 243 dispatch arms) | No | Windows-only | 14 (windows_api_tests) |

Native module count = 9; VM-only module count = 16. Functions of note:
`Math.pow` exists; no `Math.log`/`exp`/`atan2`, no `String.format`, no
`Collections.map/filter/sort`, no `Random` in native, etc.

### 5.2 Notable gaps in the standard library
- No `String.format`/`sprintf`, regex, or Unicode-aware case folding beyond
  Rust's `to_uppercase`.
- No collection higher-order functions (`map`, `filter`, `sort`, `range`).
- No environment-variable-free `Files` streaming/append-lines, no `stdin`.
- No process/thread stdlib available in native builds.
- `JSON` not available natively despite being portable.
- No date formatting beyond `DateTime` (VM-only).
- No filesystem symlink/permission/stat metadata APIs in native.
- `Random` uses a non-cryptographic xorshift state and is not seeded from OS
  entropy by default (`stdlib_extra.rs:15`).

---

## 6. Desktop UI

- **Legacy (`src/ui.rs`, `src/ui/backend.rs` + `src/ui/frontend/*`)** — Windows-only
  WebView2 host via `tao`/`wry` (optional deps, `legacy-vm` feature). Provides
  window options (min/max, resizable, background, theme, on_close), components
  (text, button, input, dropdown, checkbox, slider, image, column, row,
  container, canvas), styles (restricted palette keys), events (click, change,
  close), live updates (`value`, `set_text`, etc. — 25 functions), multiple
  windows, validation of callback names and argument counts. Requires the
  Microsoft Edge WebView2 Evergreen Runtime. No general filesystem/network API
  in the frontend; JSON bridge only.
- **Native (`src/native/ui.rs`)** — Win32 `CreateWindowExW` window with `STATIC`
  labels only (text/row/column/container/window/show). No buttons, inputs,
  images, events, styling, threads, or multi-window state; blocks in
  `GetMessageW` until close and invokes optional top-level `on_close`
  (native/ui.rs:44-125, 140-330). Non-Windows errors.
- **Roblox export (`src/roblox.rs`)** — compiles a narrow UI-declaration subset
  to Luau for LocalScripts; unsupported components produce errors
  (roblox.rs:188, 273, 448, 505).
- **Missing UI capabilities:** layout engine beyond padding/gap/row (native),
  scroll views, lists/tables, menus/toolbars, native dialogs, drag/drop,
  keyboard/focus/accessibility, window icons/titles updates, animations,
  drawing on canvas beyond the `Draw` command list, and all UI on non-Windows.

---

## 7. CLI and developer experience

**Commands (src/main.rs USAGE):** `run`, `<file>`, `build`, `compile`,
`build --target roblox`, `--version`, `--about`, `--check-update`, `--update`,
`--update --yes`, `doctor`, `help`, `--help`. `legacy-run` only in legacy-vm builds.
Exit codes: 0 success, 1 runtime/compile/update failure, 2 usage error.

**Implemented:**
- Native build/run (`nova build`, `nova run`), Roblox export (`--target roblox`),
  `--debug|--release`, `-o`.
- Version reporting from Cargo.toml (`--version`, `--about`), diagnostics
  (`doctor` shows version, exe path, platform, stdlib, native target, native
  backend/rustc path, install dir, update source + latest release).
- Update checks/installs via GitHub Releases API with SHA-256 verification,
  staging, rollback and optional standalone `nova-updater.exe` helper.
- Errors include path:line:column; runtime categories (e.g. `division_by_zero`).

**Missing developer tooling (none of these exist in the repo):**
- Formatter, linter, language server (LSP), syntax highlighting definitions,
  REPL, debugger (no breakpoints/stepping; only source locations), test runner/
  test framework for Nova programs, project scaffolding (`nova init`), package
  manager, build cache for `nova run`, profiler, doc generator, `nova check`
  (syntax-only check), version control integration.

**Workflow gaps:**
- `nova run` recompiles from scratch through `rustc` each time (~7–8 s).
- `nova build` requires a full Rust toolchain (bundled in installers, PATH for
  source checkouts) — a heavy runtime dependency for a language.
- No stdin/REPL support (VM is library-embedded; CLI lacks interactive mode).
- No `nova doctor` check of the *bundled* `native-toolchain` contents vs
  environment, and no diagnostics for missing WebView2.

---

## 8. Testing and reliability

### 8.1 Test run results (this audit)

Environment: Windows x64, Rust 1.101.0. All commands `cargo test --locked`.

| Target | Result | Time |
|---|---|---|
| `--lib` | 29 passed, 0 failed | fast |
| `lexer_tests` | 10 passed | fast |
| `parser_tests` | 30 passed | fast |
| `runtime_tests` | 17 passed | fast |
| `value_tests` | 3 passed | fast |
| `stdlib_tests` | 20 passed | 0.7 s |
| `windows_api_tests` | 14 passed in one run; **13 passed, 1 failed** in two subsequent runs | 0.2 s |
| `github_release_tests` | 9 passed | 18 s incl. compile |
| `native_backend` | 3 passed | 524.7 s |
| `--features legacy-vm`: `class_tests` | 21 passed | 0.01 s |
| `--features legacy-vm`: `compiler_tests` | 4 passed | fast |
| `--features legacy-vm`: `import_tests` | 9 passed | 0.07 s |
| `--features legacy-vm`: `integration_tests` | 9 passed | 9.7 s |
| `--features legacy-vm`: `memory_tests` | 10 passed | 0.03 s |
| `--features legacy-vm`: `ui_tests` | 4 passed | 0.01 s |
| `--features legacy-vm`: `vm_tests` | 27 passed | 0.01 s |

**Totals:** 219 tests, 218 reliably passing; the windows window test is
intermittently failing (see below).

### 8.2 Known failing / flaky test
- `windows_api_tests::windows_window_queries_screen_and_cursor` failed in 2 of 4
  runs with:
  `Windows.Window.children failed: ... Windows error 87: The parameter is incorrect.`
  It passed once earlier in the same session. The test picks the first visible
  window on the desktop (`visible_list[0]`) and calls `Windows.Window.children`
  (tests/windows_api_tests.rs:1705-1745). The `.children` implementation
  (`src/stdlib_windows/window.rs:85-103`) calls `EnumChildWindows` and reads
  `GetLastError()` when it returns 0 without first resetting the error; a stale
  error code is a plausible explanation. This is **environment-sensitive and
  likely a real error-handling bug**, not a compile/test flake only.

### 8.3 Test coverage observations
- **Well tested:** lexer, parser, VM semantics, classes, imports, value
  operations, memory module, windows API, native backend sample programs
  (compares to VM when `legacy-vm` enabled), GitHub update API (mock server).
- **Untested behaviour:** `Random`, `Crypto`, `CSV`, `Logging`, `DateTime`,
  `HTTP`, `Network`, `Archive`, `Image`, `Program`, `Automation` (validation
  only), `Draw` (command buffer only), the full legacy `UI` host (only model
  tests), `roblox.rs` exporter (no tests), and most CLI error paths beyond
  the native_backend cases.
- **CI coverage gap:** `.github/workflows/ci.yml` runs `cargo test --locked`
  (which skips all `required-features = ["legacy-vm"]` targets) and then only
  `--features legacy-vm --test native_backend`. The legacy suites
  (class/compiler/import/memory/ui/vm/integration) are **never run in CI**.
- No tests for the updater's actual install/rollback (`nova --update`), only
  the GitHub parsing/checksum layer (github_release_tests).
- No tests for installer scripts (PowerShell `Nova.iss` manual checks only).

### 8.4 Reliability/robustness observations
- 173 `.unwrap()/.expect(` calls and 34 `panic!/unreachable!` in `src/`
  (many are safe invariants; a few are on external data such as
  `src/stdlib_windows/native.rs:279,296`).
- 991 `unsafe` occurrences (almost all Win32 FFI in `stdlib_windows/`, `native/ui.rs`).
- In one combined run of several test binaries the shell timed out at 900 s
  even though every target printed its result; a `cargo` process was observed
  still alive afterwards. Individual re-runs returned promptly; not reproduced.
  Worth investigating as a possible lingering-process/harness issue.
- `src/parser.rs.backup` is a tracked stale copy of the parser (not compiled).
- `nova run` compiles then runs; compile failures leave temp application dirs
  that the toolchain cleans (`native/toolchain.rs` cleanup) — verified only by
  code inspection.

---

## 9. Performance (measured, not estimated)

Measurements on this machine, release build of `nova.exe` (4,347,392 bytes;
debug 16,423,936 bytes; `nova-updater.exe` 750,592 bytes).

| Metric | Value | Notes |
|---|---:|---|
| `nova --version` startup | 57–83 ms (1st run 766 ms incl. cold start/PowerShell) | 4 runs |
| `nova run examples/hello.nova` | ~7.9 s | includes full rustc compile |
| `nova build examples/hello.nova -o …` (debug default) | ~6.65 s | also builds object file |
| Built hello executable | ~70–75 ms run time | standalone |
| Built hello executable size | 419,328 bytes | debug profile |
| `nova --version` (debug build) | 0.02 s | — |

Benchmark gaps: no benchmark suite exists in the repository; no memory-usage
measurements; no compiler throughput scaling test; no runtime microbenchmarks
(arithmetic/string/lexer); no comparison of native vs VM runtime speed.

---

## 10. Installer, updater, distribution

### 10.1 Verified from source
- **`packaging/package.ps1`** — builds `nova` + `nova-updater` (`--release`,
  static CRT via `RUSTFLAGS`), stages binaries + `stage-native-toolchain.ps1`
  output + LICENSE/README, writes `dist/Nova-<ver>-windows-x64.zip` (contents at
  archive root) and `dist/SHA256SUMS` (`<sha>  <zip>`), removes stage dir.
- **`src/updater.rs`** — `extract_zip` (path-traversal and zip-bomb guards),
  `stage_package`, `verify_installation` (`nova.exe --version`), `apply_and_rollback`
  with backup/restore, `apply_wait` (replace running exe via helper),
  `default_install_dir` = `%LOCALAPPDATA%\Programs\Nova`.
- **`src/github_release.rs`** — default base `https://api.github.com/repos/Unc0mpiled/Nova`
  (override `NOVA_GITHUB_API_BASE`), `releases/latest`, 404 → "no releases",
  403 rate-limit message, drafts/prereleases filtered, asset `*-windows-x64.zip`
  + `SHA256SUMS` lookup, `checksum_for` parsing and verification.
- **`src/bin/nova-updater.rs`** — `--apply <dir|zip> --install-dir <dir> [--wait]`,
  `--version`, `--help`; no manifest verification mode (removed).
- **`src/main.rs`** — `--check-update`, `--update`, `--update --yes` flow with
  confirmation prompt, download/size display, apply via helper when the running
  exe is inside the install dir, else in-process.
- **`installer/Nova.iss`** — per-user install (`PrivilegesRequired=lowest`,
  `{localappdata}\Programs\Nova`), optional PATH edit via `HKCU\Environment`
  with marker/backup, optional association, Start Menu/Desktop shortcuts,
  WebView2 detection/download via `curl.exe` with Authenticode PowerShell check,
  uninstall cleans only Nova-owned entries. Version default `0.1.0` if `MyAppVersion`
  is not defined; packaged real number comes from build script.
- **`installer/Install-Nova.ps1`** — message-only stub (refuses to install; directs
  to Inno Setup installer and `nova --update`).
- **`.github/workflows/ci.yml`** — fmt, tests, clippy (Windows all features),
  build on Ubuntu + Windows.
- **`dev.yml`** — tests + debug/release build artifacts.
- **`release.yml`** — tag `v*` → version match check → tests → package →
  Inno Setup → append installer hash to SHA256SUMS → upload artifacts → `gh release create`.

### 10.2 Installer/updater checks (static only in this environment)
- Version reporting: single source `Cargo.toml`; `build.rs` exports it; `nova
  --version` prints `Nova 0.1.1 (x86_64-pc-windows-msvc, release)` (tested).
- Update check: `nova --check-update` exercised against the live GitHub API —
  returned "Nova is up to date (0.1.1)" (tested, earlier in session).
- Packaging: `package.ps1 -Version 0.1.1 -SkipBuild` was executed; produced
  zip (166,183,017 bytes) + SHA256SUMS; hashes matched.
- Release assets: GitHub release v0.1.1 had zip + SHA256SUMS (replaced during
  session; digests matched).
- **Not verified here:** running the Inno Setup installer (no `iscc` in this
  environment), actual update install end-to-end, uninstall cleanup, PATH edit
  after real install, WebView2 download path, clean-machine install.
- **Documentation consistency issues:** `docs/native-compiler.md` still shows
  `./packaging/package.ps1 -Channel dev` (the `-Channel` parameter was removed);
  README says "Cargo 1.88 or newer" while `Cargo.toml` says `rust-version = "1.85"`;
  `docs/architecture_assessment.md`, `docs/language_specification.md`,
  `docs/types.md`, `docs/syntax.md` describe a stale 0.1.0/VM-only state.
- **Configuration requirements to distribute an official release:** none of the
  old manifest/signing env secrets are needed any more, but a release still
  requires (a) a GitHub tag matching Cargo.toml, (b) a `*-windows-x64.zip`
  asset and a `SHA256SUMS` asset on the GitHub release, (c) for the installer,
  Inno Setup on the runner and (for WebView2 bootstrapper downloads) internet
  access; code signing (Authenticode) is still not set up (known limitation in
  docs/releasing.md). `NOVA_GITHUB_API_BASE` can redirect update checks.

### 10.3 Linux readiness
- Crate builds for native on Linux per CI config; Windows-only modules are
  cfg-gated (`src/lib.rs:11-12`), legacy UI depends on Windows-only crates.
- No Linux installer/packaging, no Linux UI backend (native UI returns error,
  legacy UI is Windows-only), no bundled Linux native-toolchain script
  (`packaging/stage-native-toolchain.ps1` is Windows PowerShell).

---

## 11. Summary of the current state

1. **Nova is a working dynamic language** with two backends: a default native
   compiler (Nova → generated Rust → rustc/LLVM → standalone exe) and an
   opt-in bytecode VM (`legacy-vm`).
2. **Core language is solid and tested**: variables, arithmetic with checked
   overflow, control flow, loops, functions (defaults, multiple returns),
   classes/methods, collections, exceptions, modules/imports, recursion,
   lambdas. 219 tests run, 218 pass reliably.
3. **The native path covers all language syntax**, but only 9 of 25 stdlib
   modules; the rest are VM-only. UI parity is minimal (Win32 static labels).
4. **The biggest engineering strengths**: shared checked semantics
   (`operations.rs`), portable stdlib shared with VM, self-contained generated
   executables, no runtime dependency for produced binaries, a real test suite
   (219 tests), mock-server GitHub API tests, rollback-capable updater.
5. **The weakest points**: documentation drift (multiple stale docs), CI not
   running the legacy test suites, missing stdlib coverage tests, slow compile
   on every `nova run`, Windows-centric stdlib/platform, and a flaky Windows
   window test with a probable `GetLastError` bug.
