# Nova — Phase 1 Implementation Report (Stabilization & Correctness)

**Date:** 2026-12-31
**Baseline commit:** `57e33a689acf3747cbbc183fbe5f426c61ff263f` (working tree also carried
uncommitted v0.1.1 version/updater refactor changes from earlier work; this
report covers the Phase 1 changes made on top of that tree)
**Environment:** Windows x64, Rust/Cargo 1.101.0, PowerShell 5.1

This phase only fixed correctness problems, semantics/consistency and
regression coverage. No new language syntax or features were added.

---

## 1. Summary of outcomes

| Item | Result |
|---|---|
| `windows_window_queries_screen_and_cursor` / `Windows.Window.children` | Fixed stale `GetLastError` handling; regression test added; 5 consecutive full-target runs pass |
| VM deadlock creating a lambda inside a function | Fixed (discovered during investigation); tests added |
| VM nested lambdas (`lambda` inside `lambda`) silently miscompiled | Fixed (worklist + unique names); test added |
| Native nested-lambda capture lost outer scope | Fixed (`in_function` while lowering lambda bodies); native/VM comparison test added |
| Native lambda snapshot semantics | Changed to shared captured environment (matches VM); tests added |
| Module-scope inconsistency | Coherent *module-closure* model implemented in both backends and documented; tests added |
| Native import confinement parity with VM | Native loader now rejects imports resolving outside the project directory |
| CI | Now runs the full legacy-VM suites (`cargo test --locked --features legacy-vm`), not just `native_backend` |
| Documentation | Corrected stale statements (scope rules, lambda captures, operators, `none`, stdlib inventory, versions, package flags) |
| Repo hygiene | Removed tracked stale `src/parser.rs.backup` |

---

## 2. Baseline (before any Phase 1 change)

**Commit:** `57e33a689acf3747cbbc183fbe5f426c61ff263f` (tree already dirty with the
earlier version/updater/CLI work; not authored in this phase).

### Baseline builds
- `cargo build --locked` — success
- `cargo build --locked --features legacy-vm` — success
- `cargo build --release --locked` — success

### Baseline test results
`cargo test --locked` (default/native):

| Target | Result |
|---|---|
| lib | 29 passed |
| github_release_tests | 9 passed |
| lexer_tests | 10 passed |
| native_backend | 3 passed |
| parser_tests | 30 passed |
| runtime_tests | 17 passed |
| stdlib_tests | 20 passed |
| value_tests | 3 passed |
| windows_api_tests | 14 passed, **1 failed** (`windows_window_queries_screen_and_cursor`, `Windows.Window.children ... Windows error 87`) |

Total: **135 passed, 1 failed** (the one failure aborts the rest of the run).

`cargo test --locked --features legacy-vm`:

| Target | Result |
|---|---|
| lib | 79 passed |
| class_tests | 21 passed |
| compiler_tests | 4 passed |
| github_release_tests | 9 passed |
| import_tests | 9 passed |
| integration_tests | 9 passed |
| lexer_tests | 10 passed |
| memory_tests | 10 passed |
| native_backend | 3 passed |
| parser_tests | 30 passed |
| runtime_tests | 17 passed |
| stdlib_tests | 20 passed |
| ui_tests | 4 passed |
| value_tests | 3 passed |
| vm_tests | 27 passed |
| windows_api_tests | 14 passed |

Total: **269 passed, 0 failed** (the flaky window test happened to pass in this run).

---

## 3. Issues investigated

### 3.1 `Windows.Window.children` stale `GetLastError` (confirmed)

**File:** `src/stdlib_windows/window.rs` (`enumerate_children`)

**Root cause (verified with a standalone Win32 probe):** `EnumChildWindows`
returns `FALSE` (0) both on failure and when the window simply has no child
windows; in the no-children case `GetLastError()` stays `ERROR_SUCCESS`.
The old code treated `ok == 0` as failure and read `GetLastError()` without
first clearing it. A stale error (e.g. `ERROR_INVALID_PARAMETER = 87` left by
the test's earlier `Windows.Window.valid(0x12345678)` call) was then reported
as this call's failure. The probe showed visible windows (e.g.
`ThumbnailDeviceHelperWnd`, `Winit Thread Event Target`) returning `false` with
`err=0` and 0 children, which is exactly the scenario the test hit when
`visible_list[0]` was such a window.

**Fix:** call `SetLastError(0)` immediately before `EnumChildWindows`; when it
returns 0, read `GetLastError()` right away and only report an error if the
code is non-zero. A zero return with ERROR_SUCCESS now yields an empty list.

**Regression test:** `windows_window_children_ignore_stale_last_error` in
`tests/windows_api_tests.rs` — seeds the thread error with 87 via
`Windows.Native.set_last_error`, then queries `Windows.Window.children` on each
currently valid visible window and requires success.

**Verification:** full `windows_api_tests` run 5 times consecutively: 15 passed
each time; the previously failing `windows_window_queries_screen_and_cursor`
also passes standalone and in the full suites.

**Note about other Win32 error sites:** `enumerate_top_level` uses
`EnumWindows`, whose callback always returns 1 (so 0 reliably means failure).
Other wrappers check the return value before `win_error`; the analysis did not
find another "zero is a valid success" API in the used set. Sites noted in the
audit (`handles.rs`, `memory.rs`, `process.rs`) read errors after genuine
failures; left as-is for this phase.

### 3.2 VM deadlock when creating a lambda inside a function (found during investigation; confirmed)

**File:** `src/vm.rs` (`Instruction::MakeClosure`)

**Root cause:** when creating a closure inside a normal function,
`captured` was set to `self.locals.last().clone()` (the same `Arc<Mutex<_>>`),
and then the code locked `captured` and then locked `locals` again to copy
entries. Locking the same mutex twice on the same thread deadlocks. This made
*any* `lambda` expression inside a function hang the legacy VM (verified with a
temporary probe: compile succeeded, `Vm::run` never returned). It was also why
`native_backend` never compared function-local lambdas against the VM.

**Fix:** restructured capture. Inside a closure (`closure_env` is `Some`), the
outer captured environment is shared and the current locals are merged into it
(locking two different mutexes; guarded with `Arc::ptr_eq`); inside a plain
function, the function's locals `Arc` *is* the captured environment (no
re-lock, no copy).

**Tests added (VM):** `lambda_inside_function_shares_captured_locals`,
`sibling_closures_share_the_same_captured_environment`.

### 3.3 VM nested lambdas miscompiled (found while adding nested tests; confirmed)

**File:** `src/compiler.rs`

**Root cause:** lambda bodies were compiled from a one-shot snapshot of the
pending-lambda list taken after `stop`. Compiling a lambda body can discover
another lambda (`lambda b: lambda c: ...`); those entries were pushed into the
now-cleared `self.lambdas` and never compiled — their `DefineFunction`
placeholder kept `entry/end = 0`, producing the runtime error
"Function '' has invalid bytecode boundaries". Names were also derived from
`self.lambdas.len()`, which would collide once the list was drained.

**Fix:** drain the lambda work list in a loop until empty, and use a monotonic
`next_lambda` counter for unique names.

**Test added (VM):** `nested_lambdas_compile_and_capture_outer_scopes`.

### 3.4 Native nested-lambda capture was empty (found while validating; confirmed)

**File:** `src/native/lower.rs` (lambda emission loop)

**Root cause:** lambda bodies are lowered after the enclosing function/block;
during that pass `self.in_function` was `false`, so an inner lambda lowered to
`rt::lambda(..., &Env::new())` (empty capture) and failed with
"Undefined variable 'a'". Also `env.insert` was used for parameters, which
would have written parameters into a captured map.

**Fix:** set `in_function = true` while lowering a lambda body; parameter
binding now goes through `rt::bind` (frame-local, shadowing captured names).

**Test:** native/VM comparison case `closure_nested` in `tests/native_backend.rs`
(expected `6`).

### 3.5 Native lambda capture was a snapshot, not a shared environment (confirmed)

**File:** `src/native/support.rs`

**Root cause:** `rt::lambda` captured `Arc::new(Mutex::new(env.clone()))`
(a copy at creation). Each call then cloned the captured map and ran with a
copy, so assignments made in the enclosing function after lambda creation were
not seen (e.g. `x = 0; f = lambda ignored: x; x = 5; return f` returned `0`
natively, `5` in the VM).

**Fix:** `Env` is now a shared handle:

- `frame: Arc<Mutex<HashMap<String, Value>>>` — the current scope's bindings;
- `captured: Option<Arc<Mutex<HashMap<String, Value>>>>` — set only while a
  closure runs, pointing at the environment shared when the lambda was created.

`Env::get` checks the frame and then the captured map; `Env::insert` updates a
captured name if it exists there (matching VM `store_variable`), otherwise the
frame; `Env::bind` writes to the frame only (parameter shadowing); `Env::capture`
returns the shared map (and, for a lambda created inside another closure,
merges the current frame into it, matching VM `MakeClosure`). Closure
invocation now uses `Env::with_captured(captured)` instead of cloning the map.

**Consequences matched against the VM:**
- mutation after lambda creation is visible (`5`);
- sibling closures share the same captured environment (`5 5`);
- nested lambdas see outer captures (`6`).

**Tests:** native_backend comparison cases `closure_after_mutation`,
`closure_siblings`, `closure_nested` (compared to VM output when `legacy-vm` is
enabled); VM unit tests in §3.2/§3.3.

### 3.6 Module-scope inconsistency (decision + implementation)

**Observed behaviour before the change (verified in both backends):**
- functions in the entry module could **not** read top-level variables
  (`Undefined variable 'outside'`);
- functions in an imported source module **could** read that module's top-level
  variables (VM: `child.imported_names.extend(module.globals.keys())`; native:
  `get()` fell back to `MODULES[ns]` for `ns != "m0"`).

The existing test suite encoded both behaviours:
`tests/vm_tests.rs::functions_do_not_capture_global_variables` and
`src/vm.rs::imported_modules_do_not_enable_global_variable_capture` required
isolation, while `tests/import_tests.rs::module_functions_use_module_imports_and_return_multiple_values`
(`get_base()` returning a module variable) and `native_backend`'s `module_state`
required module functions to see module state. Documentation said globals never
pass into functions.

**Decision — coherent *module-closure* model:**

1. A function can read the top-level variables **of the module in which it is
   defined** — the entry module or an imported source module.
2. It can never read **another module's** variables unless they are passed as
   parameters or reached explicitly through a module reference (`pkg.value`).
3. Assignment inside a function creates or updates a **function-local** binding;
   it does not mutate module-level state (Python-like, no `global` keyword).
4. Lambdas capture the enclosing function's local scope by shared reference.
5. Module imports (`get`) remain visible inside that module's functions.
6. Imports are confined to the entry program's directory tree in **both**
   backends (native now enforces this too — see §3.7).

This preserves the two existing module-state tests, removes the entry-module
exception, and keeps strict boundaries between modules.

**Implementation:**
- **VM (`src/vm.rs`):** `lookup_variable` now always falls back to
  `self.globals` (the defining module's namespace for the current VM;
  imported module functions run in a child VM whose `globals` is that module's
  globals). Removed the special-case `child.imported_names.extend(...)` of
  module globals from `call_source_function`. Assignment behaviour is unchanged
  (`store_variable` writes function locals unless the name is a captured
  closure variable).
- **Native (`src/native/support.rs`, `src/native/lower.rs`):** a new
  thread-local `MODULE_ENVS` registers each module's top-level `Env` as soon as
  its initializer starts (`rt::begin_module(ns)`, called from the generated
  `initialize` in place of `Env::new()`). `get()` falls back to
  `MODULE_ENVS[ns]` after checking the local env, imports, and symbols — so a
  function only sees the variables of its own namespace. Removed the old
  `MODULES[ns]` fallback for imported modules (that `MODULES` map is still
  used for module member access such as `pkg.value`, which is explicit and
  available from top-level and from inside functions).

**Tests changed / added:**
- `src/vm.rs`: `imported_modules_do_not_enable_global_variable_capture` was
  replaced by `functions_read_their_own_module_variables` (now asserts `4`);
  added `function_assignment_creates_a_local_and_does_not_mutate_module_variables`.
- `tests/vm_tests.rs`: `functions_do_not_capture_global_variables` was replaced
  by `functions_read_module_globals_but_do_not_mutate_them`.
- `tests/import_tests.rs`: added
  `module_functions_read_their_own_module_variables_but_not_other_modules`
  (module `state.read()` returns updated `8`; module `reader.peek()` for
  another module's `hidden` fails with `Undefined variable 'hidden'`).
- `tests/native_backend.rs`: kept `module_state` (`8 8`), added
  `function_reads_module_global` (`4`), `function_assignment_is_local` (`9 4`),
  and `module_functions_cannot_read_another_modules_variables` (expects
  `Undefined variable 'hidden'`).

### 3.7 Native import path confinement parity

**File:** `src/native/lower.rs`

The legacy VM rejects module paths whose canonical path is outside the entry
project directory; the native loader performed no check. The native `Lower` now
records the canonical entry directory (`root`) and `load()` rejects any
canonicalized module path that is not inside it
("ImportError: ... resolves outside the project directory ..."). Source syntax
cannot express `..`, so this mostly guards symlink escapes, matching the VM.

### 3.8 CI coverage of the legacy VM suites

**File:** `.github/workflows/ci.yml`

Previously CI ran `cargo test --locked` (which silently skips every
`required-features = ["legacy-vm"]` target) and only
`--features legacy-vm --test native_backend`. The gated suites (`class_tests`,
`compiler_tests`, `import_tests`, `integration_tests`, `memory_tests`,
`ui_tests`, `vm_tests`) were never executed in CI.

Changed to:
- `Test (native backend)` → `cargo test --locked`
- `Test (legacy VM suites and native/VM comparison)` → `cargo test --locked --features legacy-vm`

Both run on the existing Ubuntu + Windows matrix, so failures are visible on
both platforms.

### 3.9 Documentation corrections (drift confirmed in the audit)

| Document | Correction |
|---|---|
| `docs/language_specification.md` | Function scope section rewritten for the module-closure model; operator section now documents `%` and `**` (previously claimed they were not source operators); stdlib table replaced with the real inventory and native/VM availability; implementation status and version updated (0.1.1, native default + legacy VM opt-in) |
| `docs/syntax.md` | Operators paragraph now lists `%` and `**`; functions paragraph describes module-closure scope |
| `docs/types.md` | `none` is now documented as a source literal (it is) |
| `docs/native-compiler.md` | Lambda capture described as shared (not a snapshot); import confinement noted; `package.ps1 -Channel dev` (removed option) replaced with `-Version 0.1.1` |
| `README.md` | Scope paragraph updated to the module-closure model and shared lambda capture; required Rust version corrected to match `rust-version = "1.85"`; test commands now mention `cargo test --features legacy-vm`; CI description updated |
| `src/parser.rs.backup` | Deleted (tracked stale copy of the parser) |

---

## 4. Files changed in this phase

| File | Change |
|---|---|
| `src/stdlib_windows/window.rs` | `SetLastError(0)` before `EnumChildWindows`; zero return with ERROR_SUCCESS treated as "no children" |
| `src/vm.rs` | `MakeClosure` deadlock fix; module-closure lookups; module globals no longer auto-imported; new VM tests |
| `src/compiler.rs` | Lambda worklist loop + monotonic lambda names (nested lambdas) |
| `src/native/lower.rs` | `begin_module` initializers; `rt::bind` for parameters; `in_function` during lambda body lowering; project-root import confinement; `root` field |
| `src/native/support.rs` | Shared `Env` (frame + captured), `begin_module`/`MODULE_ENVS`, `bind`, module-closure `get()`, shared closure invocation/capture |
| `.github/workflows/ci.yml` | Run complete `--features legacy-vm` suite |
| `tests/windows_api_tests.rs` | New regression test for stale `GetLastError` |
| `tests/native_backend.rs` | New comparison cases (closures, module scope) + module boundary test |
| `tests/vm_tests.rs` | Scope test updated to the module-closure model |
| `tests/import_tests.rs` | Module-scope boundary test |
| `README.md`, `docs/language_specification.md`, `docs/syntax.md`, `docs/types.md`, `docs/native-compiler.md` | Documentation corrected |
| `src/parser.rs.backup` | Deleted |

Also in the working tree before this phase (not Phase 1 edits): the v0.1.1
version/updater refactor and CLI de-duplication changes
(`src/main.rs`, `src/updater.rs`, `src/github_release.rs`, `src/version.rs`,
`src/bin/*`, `packaging/*`, `.github/workflows/release.yml`, `Cargo.*`,
`docs/releasing.md`, `docs/install-windows.md`, `installer/Install-Nova.ps1`,
deleted `nova-sign.rs`, `tests/update_test.rs`, `tests/e2e_update.ps1`).

---

## 5. Tests added (total)

| Test | Where | Covers |
|---|---|---|
| `windows_window_children_ignore_stale_last_error` | `tests/windows_api_tests.rs` | §3.1 |
| `lambda_inside_function_shares_captured_locals` | `src/vm.rs` | §3.2 + §3.5 semantics (VM) |
| `sibling_closures_share_the_same_captured_environment` | `src/vm.rs` | multiple closures |
| `nested_lambdas_compile_and_capture_outer_scopes` | `src/vm.rs` | §3.3 |
| `functions_read_their_own_module_variables` | `src/vm.rs` | §3.6 |
| `function_assignment_creates_a_local_and_does_not_mutate_module_variables` | `src/vm.rs` | §3.6 |
| `functions_read_module_globals_but_do_not_mutate_them` | `tests/vm_tests.rs` | §3.6 |
| `module_functions_read_their_own_module_variables_but_not_other_modules` | `tests/import_tests.rs` | §3.6 |
| `closure_after_mutation`, `closure_siblings`, `closure_nested`, `function_reads_module_global`, `function_assignment_is_local` | `tests/native_backend.rs` (table, compared with VM when `legacy-vm` is on) | §3.4, §3.5, §3.6 |
| `module_functions_cannot_read_another_modules_variables` | `tests/native_backend.rs` | §3.6 |

No tests were deleted to make the build pass; two tests whose *expectations*
encoded the old inconsistent scope rule were rewritten to the new, documented
model (listed in §3.6).

---

## 6. Test results after implementation

### Default (native) configuration — `cargo test --locked`

| Target | Before | After |
|---|---|---|
| lib | 29 passed | 29 passed |
| github_release_tests | 9 | 9 |
| lexer_tests | 10 | 10 |
| native_backend | 3 | **4** |
| parser_tests | 30 | 30 |
| runtime_tests | 17 | 17 |
| stdlib_tests | 20 | 20 |
| value_tests | 3 | 3 |
| windows_api_tests | 14 passed / 1 failed | **15 passed / 0 failed** |

**Total after: 137 passed, 0 failed.**

### Legacy-VM configuration — `cargo test --locked --features legacy-vm`

| Target | Before | After |
|---|---|---|
| lib | 79 | **83** |
| class_tests | 21 | 21 |
| compiler_tests | 4 | 4 |
| github_release_tests | 9 | 9 |
| import_tests | 9 | **10** |
| integration_tests | 9 | 9 |
| lexer_tests | 10 | 10 |
| memory_tests | 10 | 10 |
| native_backend | 3 | **4** |
| parser_tests | 30 | 30 |
| runtime_tests | 17 | 17 |
| stdlib_tests | 20 | 20 |
| ui_tests | 4 | 4 |
| value_tests | 3 | 3 |
| vm_tests | 27 | 27 |
| windows_api_tests | 14 | **15** |

**Total after: 276 passed, 0 failed.**

### Builds
- `cargo build --locked` — success
- `cargo build --locked --features legacy-vm` — success

### Lint / format
- `cargo fmt --all -- --check` — clean
- `cargo clippy --all-targets --locked -- -D warnings` — clean
- `cargo clippy --all-targets --locked --features legacy-vm -- -D warnings` — clean

### Repeated runs of the previously flaky Windows test
- `cargo test --locked --test windows_api_tests` run 5 times after the fix:
  15 passed each time (0 failed).
- The previously failing `windows_window_queries_screen_and_cursor` passes both
  standalone and in full-suite runs.

### Examples (native `nova run`)
- `examples/hello.nova` → exit 0, "Hello from Nova!"
- `examples/classes.nova` → exit 0
- `examples/imports.nova` → exit 0, "25 9 nested Nova module"
- `examples/exceptions/basic.nova` → exit 0, "caught: Division by zero."

### Native/VM consistency
`cargo test --locked --features legacy-vm --test native_backend` passes: the VM
reference output equals the native output for all 24 table cases (including the
new closure and scope cases) and the three other native tests. `lambda_global`
was also checked manually through both `nova run` and `nova legacy-run`
(both print `10`).

---

## 7. Remaining problems / unresolved items

1. **`windows_memory_remote_access_regions_and_scan` flaked once** during a full
   parallel `cargo test` run (`assert_eq!(state, "free")` after `VirtualFreeEx`;
   the just-freed address range can be reused by concurrent tests in the same
   process). It passes standalone and 3/3 repeat full-target runs; this is a
   parallel-test race, unrelated to the Phase 1 fixes and left unchanged. It
   should be hardened separately (e.g. accept the re-used state or serialize the
   memory tests).
2. **Long-running `cargo test` pipeline did not close** in this environment
   after every target printed its results (observed twice; the test binaries
   themselves had exited and no process remained). This matches the observation
   from the audit. It appears to be a stdout-handle inheritance issue from a
   child process (e.g. WebView2 helper); CI has no such pipeline and recorded
   results normally. Not fixed.
3. **Win32 error-reading sites without `SetLastError(0)`** elsewhere in
   `stdlib_windows` were reviewed but not modified; they only read the error
   after an API reports failure where that is documented to be meaningful.
   If a future flake appears, apply the same reset-before-call pattern.
4. **Audit items intentionally not addressed in Phase 1** (new features/phase 2+):
   native stdlib parity for VM-only modules, tooling (`nova check`, formatter,
   LSP, REPL, debugger), language additions, code signing. `docs/architecture_assessment.md`
   remains a historical snapshot and was not rewritten.
5. The working tree still contains the earlier (pre-Phase-1) version/updater
   refactor and CLI de-duplication changes; a single commit was not created
   during this phase.

---

## 8. Language semantics decisions recorded

- **Module scope:** functions read their own module's top-level variables and
  module imports; other modules' variables are hidden unless passed or accessed
  through a module reference. Assignment in a function is local (never mutates
  the module namespace). Documented in `README.md`,
  `docs/language_specification.md` §7.6, and `docs/syntax.md`.
- **Closures:** lambdas capture the enclosing function's environment by shared
  reference in both backends; assignments after creation and sibling closures
  observe the same environment; nested lambdas capture outer scopes.
- **Imports:** confined to the entry program's directory tree in both backends.
