# Nova — Prioritized Development Roadmap

**Date:** 2026-12-31
**Basis:** findings in `AUDIT_CURRENT_STATE.md`,
`AUDIT_MISSING_FEATURES.md`, `AUDIT_BUGS_AND_IMPROVEMENTS.md`.

Priority tags: **P0** = critical fix / correctness, **P1** = must-have next,
**P2** = valuable, **P3** = optional/later.

Dependencies are listed as "needs:".

---

## Phase 0 — Stabilize (P0, do first)

| # | Item | Depends on | Why |
|---|---|---|---|
| 0.1 | Fix `Windows.Window.children` stale `GetLastError` handling; audit all Win32 wrappers for `SetLastError(0)` | — | Real intermittent test failure; wrong errors at runtime |
| 0.2 | Make `windows_window_queries_screen_and_cursor` create its own window | 0.1 | Removes desktop-dependency flake |
| 0.3 | Make CI run the full test suite: `cargo test --features legacy-vm` (all gated targets) + default targets | — | 84 legacy tests currently never run in CI |
| 0.4 | Remove tracked cruft: `src/parser.rs.backup`, `tests/diag*.ps1`, stale tracked scripts | — | Hygiene; avoids keeping a stale parser copy |
| 0.5 | Commit / reconcile the working tree (version/updater refactor) or amend release tag | — | Release v0.1.1 assets were built from uncommitted changes |
| 0.6 | Fix documentation drift: `docs/syntax.md` (`%`, `**`), `docs/types.md` (`none` literal), `docs/language_specification.md` (stdlib table/version), `docs/architecture_assessment.md`, `docs/native-compiler.md` (`-Channel dev`), README Rust version | — | Users are currently misled |
| 0.7 | Decide the function-scope rule and make native/VM consistent; update spec | — | Fundamental semantic inconsistency (§1.5) |
| 0.8 | Native import confinement parity with VM (canonical path under project root) | — | Security/consistency |
| 0.9 | Investigate the possible test-run hang (test binary not exiting) | 0.3 | Reliability of the test harness |

**Exit criteria for Phase 0:** CI green on both features on Windows + Linux;
docs match reality; no known flaky test.

---

## Phase 1 — Native stdlib parity (P1)

Goal: the default (native) build should support the same portable library
surface as the VM.

| # | Item | Depends on |
|---|---|---|
| 1.1 | Register `JSON` for native (portable already via serde_json) + tests | — |
| 1.2 | Bring `Random`, `Crypto`, `CSV`, `Logging`, `DateTime` to native + tests | 1.1 pattern |
| 1.3 | Bring `HTTP`, `Network`, `Archive`, `Image` to native (crates already exist) + tests | — |
| 1.4 | Bring `Process`/`Program` (portable subset: list/info/exists) to native | 1.3 |
| 1.5 | Add behaviour tests for all modules currently only tested for registration | 1.1–1.4 |
| 1.6 | Native `UI` beyond static text: buttons/inputs/events (Win32) — or explicitly document as VM-only | — |

**Why now:** the most visible limitation of the default build; most code is
already portable, so this is mostly wiring + tests.

**Dependencies note:** the native generator splices `portable*.rs` into generated
programs, so any module added must be reflected in `native/lower.rs` list and
`native/support.rs` dispatch.

---

## Phase 2 — Language semantics and ergonomics (P1)

| # | Item | Depends on | Notes |
|---|---|---|---|
| 2.1 | Constants (`const`) | — | Lexer/parser/AST/compiler/native |
| 2.2 | Module-level state access from functions (if §0.7 chooses to allow) or a clean alternative | 0.7 | Affects closures |
| 2.3 | True shared closure capture in native (match VM) | 2.2 | `Arc<Mutex<Env>>` style |
| 2.4 | `switch`/`match` or pattern matching | — | Syntax decision |
| 2.5 | Inheritance or interface/traits | — | Class model change |
| 2.6 | Enums / variant types | 2.4 | — |
| 2.7 | Bitwise operators | — | Lexer/parser/operations/native |
| 2.8 | Named/default arguments for user functions | 2.1 optional | Defaults already exist positionally |

---

## Phase 3 — Developer tooling (P1/P2)

| # | Item | Depends on | Notes |
|---|---|---|---|
| 3.1 | `nova check` (parse + static checks without rustc) | — | Fast feedback |
| 3.2 | Compile cache for `nova run` | — | Hash source → exe; biggest DX win |
| 3.3 | Formatter (`nova fmt`) | — | Parser must round-trip |
| 3.4 | Linter (`nova lint`) | — | Unused vars, shadowing |
| 3.5 | Syntax highlighting grammar (TextMate/Tree-sitter) + VS Code extension | — | Low effort, high adoption |
| 3.6 | REPL (VM or interpreter-based) | legacy-vm or a tree-walker | `runtime.rs` can seed it |
| 3.7 | Debugger (source maps + breakpoints) | 3.2 | Hard; needs design |
| 3.8 | Test framework (assertions/runner) | 3.1 | Convention over framework |
| 3.9 | `nova init` project scaffolding | — | Small |
| 3.10 | LSP server | 3.1/3.4 | Large |
| 3.11 | Benchmark harness | — | Prevent perf regressions |
| 3.12 | Profiler hooks | 3.7 | Later |

---

## Phase 4 — Platform and distribution (P2)

| # | Item | Depends on |
|---|---|---|
| 4.1 | Code-sign `nova.exe` and installer (Authenticode) | — |
| 4.2 | Signing of release `SHA256SUMS` (minisign/cosign) + updater verifies signature | 4.1 |
| 4.3 | Automated installer e2e test (install/upgrade/uninstall/PATH/assoc) | — |
| 4.4 | Linux packaging (tarball/deb) + Linux CI native tests as release gate | 0.3 |
| 4.5 | Linux native-toolchain staging script (PowerShell→shell) | 4.4 |
| 4.6 | Cross-platform UI strategy (document Windows-first or add a toolkit) | 1.6 |
| 4.7 | Update fallback/mirror for GitHub rate limits | — |
| 4.8 | Windows ARM64 / other targets | — |

---

## Phase 5 — Advanced / long-term (P3)

| # | Item | Depends on |
|---|---|---|
| 5.1 | Concurrency primitives (`Thread`, channels, async) | — |
| 5.2 | Package manager (`nova add`, lockfile, registry) | 3.9, 3.1 |
| 5.3 | Native extensions API (documented C ABI, loading `.dll`) | — |
| 5.4 | Static typing / gradual typing | parser changes |
| 5.5 | WebAssembly target | — |
| 5.6 | Language server completion/rename | 3.10 |
| 5.7 | Generators/`yield`, interfaces, operator overloading | 2.4/2.5 |

---

## Recommended implementation order (summary)

1. **Phase 0** (correctness + CI + docs).
2. **Phase 1** (native stdlib parity) — biggest user-visible gain, low risk.
3. **Phase 3.1–3.2** (`nova check`, compile cache) — biggest DX gain.
4. **Phase 2** selected language items: constants, closure capture parity,
   bitwise ops; then classes/enums.
5. **Phase 4** identity/signing and Linux packaging.
6. Everything else.

### Fast wins (small effort, large payoff)
- Fix `GetLastError` handling (0.1).
- CI legacy test job (0.3).
- Native JSON registration (1.1).
- Docs corrections (0.6).
- `nova check` + compile cache (3.1, 3.2).
- Syntax highlighting definitions (3.5).

### Things that should **not** be started yet
- **Debugger/LSP/REPL** before `nova check` + stable semantics.
- **Package manager** before deterministic builds (`nova check`, cache) and a
  test framework exist.
- **Async/threading in the language** before closures/scope semantics are
  settled.
- **Cross-platform UI toolkit** before deciding whether UI is part of the
  language's core promise (currently Windows-only/legacy-VM).
- **Custom IR or LLVM-direct codegen** — rustc-based backend works; optimize
  the pipeline (cache) first.
- **New syntax sugar** (match/ternary/decorators) before fixing the
  documented/implemented mismatches and scoping rules.

---

## Dependency map (text form)

```
0.1 fix GetLastError ──► 0.2 window test
0.3 CI legacy tests ──► 0.9 hang investigation
0.7 scope rules ──► 2.2 module state access ──► 2.3 closure parity
1.1 JSON native ──► 1.2 portable modules native ──► 1.5 tests
1.3 HTTP/Network/Archive/Image native ──► 1.4 Process portable
3.1 nova check ──► 3.2 compile cache ──► 3.7 debugger
3.1 ──► 3.4 linter ──► 3.10 LSP
3.9 init ──► 5.2 package manager
4.1 signing ──► 4.2 signed checksums ──► 4.3 installer e2e
```
