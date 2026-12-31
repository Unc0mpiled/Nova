# Nova — Bugs, Incomplete Implementations & Improvements

**Date:** 2026-12-31
**Scope:** evidence-based findings from reading the source, running the test
suites and exercising the CLI. No fixes were applied.

Severity scale: **High** (correctness or reliability), **Medium** (gap or
inconsistency users will hit), **Low** (hygiene/quality).

---

## 1. Existing bugs / reliability defects

### 1.1 `Windows.Window.children` returns stale `GetLastError` (High, intermittent)
- **Evidence:** `tests/windows_api_tests.rs:1705` fails intermittently (2 of 4
  runs this session) with `Windows.Window.children failed: Windows error 87:
  The parameter is incorrect.` It passes in some runs.
- **Cause (source):** `src/stdlib_windows/window.rs:85-103` calls
  `EnumChildWindows`; when it returns 0, the code reads `GetLastError()` without
  first calling `SetLastError(0)`. `GetLastError` may carry a stale code from a
  previous API call. Also `EnumChildWindows` returning 0 does not reliably mean
  failure with an error code.
- **Fix direction:** `SetLastError(0)` before the call, distinguish by
  `GetLastError() != 0` only after, or always return an empty vector on 0.

### 1.2 Flaky/unsafe test picking `visible_list[0]`
- **Evidence:** test code (`tests/windows_api_tests.rs:1742`) uses the first
  visible window from desktop enumeration; desktop composition varies per
  environment, making the assertion non-deterministic.
- **Fix direction:** create an own window for the test (as other UI tests do)
  instead of enumerating the live desktop.

### 1.3 Possible test-run hang (Medium)
- **Evidence:** one combined `cargo test` run (7 targets) printed all results but
  the shell command did not return within the 900 s timeout; a `cargo` process
  was still alive. Individual re-runs returned normally (github_release_tests
  in 18 s including compile).
- **Note:** not reproduced; possibly a test binary not exiting (e.g., a
  background thread/listener) or a harness quota issue. Worth watching.

### 1.4 Native import path not confined to project directory (Medium)
- **Evidence:** VM rejects out-of-project paths (`vm.rs:1047-1092` requires
  canonical path `.starts_with(root)`), the native loader
  (`native/lower.rs::load`) has no equivalent check. Source syntax cannot express
  `..` (module paths are identifier segments), so this is only reachable via a
  symlink inside the project pointing outside.
- **Impact:** inconsistent security/semantics between backends.

### 1.5 Function scope inconsistency (Medium)
- The language spec (`docs/language_specification.md` §7.6) says globals/module
  bindings do not pass into functions. Verified: a main-module function cannot
  read a top-level variable (native: `Nova error: Undefined variable 'x'`,
  VM test `imported_modules_do_not_enable_global_variable_capture`).
- Yet imported module functions read their module's top-level variables
  (`tests/native_backend.rs` `module_state`: `pkg/state.nova` `function read():
  return value` → works in both backends).
- **Impact:** confusing scoping rules; docs and behaviour disagree.

### 1.6 Closure capture semantics differ between backends (Low/Medium)
- VM closures capture and share an environment (`Arc<Mutex<HashMap>>`,
  `vm.rs:702-730, 1533-1561`), native lambdas snapshot the local environment
  (docs/native-compiler.md states this). Programs whose lambdas mutate captured
  values can behave differently between paths.

### 1.7 `GetLastError` pattern repeated elsewhere (Low)
- Several `stdlib_windows` call sites check `last_error()` after failure returns
  without `SetLastError(0)` (`handles.rs:129`, `memory.rs:88,123`,
  `process.rs:76,112,133,149,260`); same stale-error class as §1.1.

### 1.8 Unwrap/expect on data in runtime paths (Low)
- 173 `.unwrap()/.expect()` calls in `src/`; examples:
  `stdlib_windows/native.rs:279,296` (`expect("buffer was just pushed")`,
  guarded but brittle), `native/support.rs:171,218,273` (`lock().unwrap()`).
  A poisoned mutex would panic instead of reporting a Nova error.

---

## 2. Incomplete implementations

| Area | Gap | Evidence |
|---|---|---|
| Native stdlib | only 9 of 25 modules (`lower.rs` list) | `native/support.rs:119`, `native/lower.rs:127-141` |
| Native UI | only window/row/column/container/text/show; static labels, no events/styling/buttons; non-Windows error | `native/ui.rs:44-125,140-330` |
| Legacy UI | Windows + WebView2 only; no general widget toolkit outside 25 functions; no menus/tables/scroll | `src/ui.rs`, `docs/ui.md` |
| `JSON` module | implemented but not in native generate list despite being portable | `stdlib.rs` vs `native/support.rs` |
| `Random` | xorshift; not seeded from OS entropy by default | `stdlib_extra.rs:15-75` |
| `Automation` | Windows-only; input synthesis | `stdlib_automation.rs:295-300` |
| Roblox exporter | narrow UI/Luau subset; errors for most constructs | `roblox.rs:188,273,448,505` |
| `Runtime` AST helper | partial subset evaluator; duplicates semantics of VM/native | `src/runtime.rs`, `tests/runtime_tests.rs` |
| Updater | install/rollback tested only at parsing/checksum layer; no automated end-to-end install test | `tests/github_release_tests.rs` |
| Installer | not built/tested here; WebView2 download signature check is a PowerShell one-liner; no Authenticode signing | `installer/Nova.iss` |
| `docs/native-compiler.md` | stale `-Channel dev` flag (removed) | `docs/native-compiler.md` |
| `docs/syntax.md` | says `%` and `**` are not Nova source operators (they are implemented) | `parser.rs:784-805` |
| `docs/types.md` | says `None` is not a source literal (it is: `Expression::None`, lexer `none`) | `docs/types.md` |
| Language spec | stdlib table is outdated (5 modules); "planned Files/Program/System/Network" are implemented; says 0.1.0 | `docs/language_specification.md:608-650` |
| `architecture_assessment.md` | pre-distribution snapshot (no CLI/version/update/native) | top of file |
| `README` vs `Cargo.toml` | README says Cargo 1.88+, `rust-version = "1.85"` | README / Cargo.toml |
| CI | legacy-vm test suites never run in CI (only native_backend with the feature) | `.github/workflows/ci.yml` |
| `src/parser.rs.backup` | tracked stale duplicate of parser | repo root listing |
| `tests/diag*.ps1` | 7 ad-hoc diagnostic scripts tracked | `tests/` |

---

## 3. Architectural weaknesses

1. **Compile-on-every-run (native).** `nova run` invokes `rustc` per execution
   (~7.9 s for hello); no build cache, module cache, or compilation server.
2. **Dual stdlib implementations** (`portable*.rs` + stdlib_extra/media/windows)
   create drift risk; `JSON` being VM-only is a symptom.
3. **Embedded runtime duplication.** Generated programs include copies of
   `tokens.rs`, `ast.rs`, `value.rs`, `operations.rs`, `portable*.rs`,
   `native/ui.rs`, `native/support.rs` — source text spliced at build time.
   Any change updates only new builds; binaries carry their own runtime.
4. **Feature gating split.** Default build omits compiler/VM/UI; tests and CI
   mostly target the native path, so VM regressions can land unnoticed.
5. **Windows-centric design.** `stdlib_windows`, Windows-only UI, and
   Windows-only platform modules (`Memory`, `Automation`, `Process` partially).
6. **Missing error-category hierarchy.** Exceptions are values (`raise` with
   optional category string); no built-in exception type system.
7. **Single-crate monolith** (33k lines in `src/`), no workspace split between
   parser/compiler/runtime/stdlib/host APIs.
8. **`Value` has ~18 variants** including UI/process/memory handles; every
   operation must be exhaustively handled — growth increases maintenance cost.
9. **Large `unsafe` surface** (991 occurrences) in the Win32 layer; correctness
   relies on hand-written FFI signatures (`stdlib_windows/ffi.rs`, 34 KB).
10. **Static globals** (`PROGRAM_ARGS: Mutex`) and shared mutable state
    (`Arc<Mutex<HashMap>>` instance attributes) make thread-safety/reentrancy
    subtle.

---

## 4. Performance opportunities

- **Build time:** `nova run` compiles through rustc every time (~7.9 s for a
  hello). A cache keyed by source hash, or an interpreter mode for quick
  feedback, would transform the inner loop.
- **Compile parallelism:** one rustc process per run; no module reuse.
- **Release settings:** generated exe is debug by default (419 KB for hello);
  `--release` only sets `opt-level=3` (no LTO, no `strip`, no `codegen-units`).
- **Startup:** ~60–80 ms for `nova --version` (process start + clap-less manual
  parsing). Acceptable, but a benchmark would track regressions.
- **`Value`/`Env` design:** `Env` is a `HashMap` with `Mutex` (native support)
  and clones; hot paths could use integer-indexed locals/slots.
- **No benchmarks** exist to prevent regressions.

Suggested benchmark suite: lexer/parser throughput (lines/s), native compile
time (small→large), runtime microbenchmarks (arith, strings, lists, dict),
startup time, binary size, memory peak.

---

## 5. Reliability & security concerns

- **Updater trust model:** SHA-256 checksum comes from the same GitHub release;
  no signature (minisign/cosign) — a compromised GitHub release or MITM with
  API access would be trusted. HTTPS protects transport only.
- **Unverified WebView2 bootstrapper:** downloaded and executed by the installer
  (Authenticode check via PowerShell); failure modes not automated.
- **No installer automation:** install/uninstall/PATH/association tested manually
  only; `tests/installer_verify.ps1` exists but is a script, not in CI.
- **Update replace path:** `apply_wait` copies over the running `nova.exe` with a
  timeout loop; failure path rolls back but the helper itself is not signed or
  verified separately (only inside the verified zip).
- **Rate limits:** unauthenticated GitHub API checks can be rate-limited (handled
  with a message, but no fallback).
- **Unsafe FFI:** correctness relies on manual Win32 signatures; stale-error
  patterns (§1.1/§1.7) already caused a flaky failure.
- **Tests not run in CI:** the VM/bytecode/class/import suites can regress.
- **Resource cleanup:** zip extraction (2 GiB / 2000-entry guards) is good; temp
  install dirs are cleaned only in the toolchain code paths that run.
- **Repository hygiene:** 22 modified / 3 deleted / 3 untracked files in the
  working tree at audit time; release artefacts were rebuilt from uncommitted
  code (historical snapshot has no single immutable release commit).

---

## 6. Improvement list (concrete)

1. Fix `enumerate_children` error handling (`SetLastError(0)` before call; don't
   read stale error) and make the window test create its own window.
2. Bring portable stdlib modules to native (JSON first; then Random, Crypto,
   CSV, Logging, DateTime, HTTP, Network, Archive, Image).
3. Decide and document function-scope rules; make native and VM identical and
   update the spec.
4. Add CI job that runs `cargo test --features legacy-vm` for all gated targets.
5. Add behaviour tests for the untested stdlib modules (Random, Crypto, CSV,
   Logging, DateTime, Program, HTTP, Network, Archive, Image).
6. Add a compile cache for `nova run` (hash source → reuse output) and a
   `nova check` fast path.
7. Update stale docs (types, syntax, language spec, architecture assessment,
   native-compiler usage) and remove `parser.rs.backup`, `diag*.ps1`.
8. Add `SetLastError(0)` idiom throughout Windows wrappers; audit FFI docs.
9. Code-sign release binaries/installer; add signature verification to updater.
10. Add a benchmark suite + CI perf smoke tests.
11. Start a tooling track: formatter, LSP, syntax highlighting, REPL.
12. Document a platform support matrix; either implement Linux UI/stdlib parity
    or state Windows-first explicitly everywhere.
