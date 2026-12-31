# Nova — Missing Features

**Date:** 2026-12-31
**Scope:** capabilities that do not exist or are only partially available in the
repository as audited in `AUDIT_CURRENT_STATE.md`. Items are split into
"genuinely important" and "optional conveniences".

---

## 1. Missing language capabilities

### 1.1 Important

| Capability | Current state | Why it matters |
|---|---|---|
| **Constants** (`const`) | No keyword; all assignments are mutable | Prevents accidental mutation; no compile-time values |
| **Scope access to module-level state** | Functions cannot read top-level variables; must pass every value in | Makes larger programs painful; spec even states "globals do not pass into a function" while imported-module functions can read module state (inconsistent) |
| **Closures with persistent, shared captured state** (native) | Native lambdas capture snapshots; VM shares an env | Functional patterns (`make_counter`, callbacks that update captured vars) do not work identically in native |
| **Inheritance / interfaces / traits** | Classes have no subclasses | Limits reuse and polymorphism |
| **Enums / sum types / pattern matching** | Not present | No exhaustive dealing with variants; no `switch`/`match` |
| **Static typing / type annotations** | Fully dynamic, runtime type errors only | No compile-time verification or IDE assistance |
| **Namespaces/modules with explicit exports** | Everything at module top level is importable by name; no `export` keyword | Accidental public API, no private names |
| **Bitwise operators** (`& | ^ << >> ~`) | Missing (no tokens) | Needed for low-level and systems work |
| **String interpolation utilities / format strings beyond f-strings** | f-strings exist; no `format`-style specifiers or padding | Output formatting is limited |
| **`continue`/`break` with labels** for nested loops | Only innermost loop | Nested loop control is awkward |
| **Ternary/conditional expression** | None | Verbose code |
| **`while` syntax** | Only `loop.repeat <condition>` | Non-idiomatic for users |
| **Concurrency primitives in the language** | Only `Windows.Thread` (VM-only, Win32) | No portable threads/async; modern general-purpose language expectation |
| **Proper module path confinement parity** | VM enforces project-dir confinement; native does not | Security/consistency gap for imports |

### 1.2 Optional conveniences

- `switch`/`match` sugar over `if/elif`.
- Generics or type inference.
- Decorators/attributes on functions/classes.
- Operator overloading.
- Default-style `main` entry (Nova requires a final `stop`).
- Named/keyword arguments.
- Spread/rest arguments.
- String slicing/indexing operators (only `String.find`, etc.).
- Optional chaining / null coalescing.
- Iteration protocol/`yield`/generators.
- `try`/`catch` without a catch variable.
- Exception hierarchy / built-in exception types (only string values + categories).
- Multiple dispatch on overloaded functions.
- Compile-time constants and `static` values.
- Module-level `from ... import` aliasing already exists.

---

## 2. Missing standard library modules and functions

### 2.1 Not available in native builds at all (VM-only today)
`JSON`, `Random`, `Crypto`, `CSV`, `Logging`, `DateTime`, `Process`, `Program`,
`HTTP`, `Network`, `Archive`, `Image`, `Memory`, `Automation`, `Draw`, full `UI`,
`Windows.*`.

These should be portable where possible — especially `JSON`, `Random`, `Crypto`,
`CSV`, `Logging`, `DateTime`, `Archive`, `Image` have no platform dependency
(they are already implemented with portable crates).

### 2.2 Missing functions in existing modules
- `Math`: no `log`, `log10`, `exp`, `atan2`, `asin`, `acos`, `sign`, `clamp`,
  `hypot`, `nan/inf` helpers, rounding modes.
- `String`: no `format`/padding, `starts_with`/`ends_with` exist; missing
  `trim_start`/`trim_end`, `capitalize`, `title`, `is_digit`, `regex` helpers,
  `char_at`/`slice` (indexing requires byte arithmetic), `parse_int`/`parse_float`.
- `Collections`: no `map`/`filter`/`sort`/`sort_by`/`reduce`/`sum`/`min`/`max`,
  `copy`/`slice`, `merge` for dictionaries, `pop`, `clear`.
- `Files`: no `stdin`/`stdout`, no streaming reader, no temp-file helper, no
  metadata timestamp/permissions, no symlinks.
- `Directories`: no recursive copy, no temp directory creation helper.
- `Paths`: no `is_absolute`, `with_extension`, `stem`.
- `System`: no `exit(code)`, `sleep`, `cpu_count` alias (it's
  `available_parallelism`), no clipboard (VM Windows has `Windows.Clipboard`).
- `Time`: no `format`/`parse`, monotonic clock, timezone handling.
- `Random`: no secure RNG, no `range(min,max)` convenience, not seeded from OS
  entropy by default.
- `Process`: native build has no process API at all; Windows has one, Unix none.
- `Network`: only DNS resolve; no sockets, TCP/UDP, TLS.
- `HTTP`: only blocking get/post/download; no headers/status/JSON helpers.
- `Archive`: only zip (no tar/gzip), no streaming.
- `Image`: pixel-level access only; no drawing/saving from raw buffers
  beyond convert/resize/crop.
- `Logging`: no levels configuration, no file sinks, no formatting placeholders.

### 2.3 Missing modules entirely (common needs for a general-purpose language)
- `Math` extensions (above), statistics.
- `Regex`.
- `Encoding` (Base64, URL encode/decode, hex).
- `Env`/`Environment` standalone (currently inside `System`).
- `Console`/`Terminal` (colours, TTY detection, prompts).
- `Stdin`.
- `Test`/assertions (testing framework for Nova programs).
- `Task`/`Thread`/`Channel` (portable concurrency).
- `Signal`/process control (cross-platform).
- `Compression` (gzip/tar).
- `SQLite`/database access.
- `Crypto` extensions (AES, signatures, secure RNG).
- `DateTime` time zones/durations.
- `Format` (printf-style).
- `Reflection`/`Introspect` (type/class info).
- `Logging` module exists (VM-only; see §2.1).

---

## 3. Missing developer tooling

| Tool | Status |
|---|---|
| Formatter (`nova fmt`) | Missing |
| Linter (`nova lint`) | Missing |
| Language server (LSP) | Missing |
| Syntax highlighting definitions (VS Code/TextMate/Tree-sitter) | Missing |
| REPL | Missing (CLI has no interactive mode) |
| Debugger (breakpoints, stepping, variables) | Missing (only source locations in errors) |
| Profiler | Missing |
| Test framework/runner for Nova programs | Missing |
| Project scaffolding (`nova init`) | Missing |
| Package manager / dependency resolution | Missing |
| Build cache for `nova run` | Missing (recompiles every time) |
| Documentation generator | Missing |
| `nova check` (parse/lint only, no build) | Missing |
| Incremental compilation / module cache | Missing |
| Project manifest format (`nova.toml` etc.) | Missing |
| IDE/editor integration (diagnostics format) | Missing |
| CI templates for Nova projects | Missing |

---

## 4. Missing platform support

- **Linux/Unix UI**: no native or WebView2-equivalent UI; `UI` legacy is
  Windows-only, native UI errors on non-Windows.
- **Linux/macOS standard library parity**: `Windows.*`, `Automation`, `Memory`
  (process attach), and parts of `Process` are Windows-only.
- **Linux packaging/installer**: no `.deb`/`.rpm`/AppImage/Homebrew; no installer
  script for Linux; README only claims "intended to build on Windows and Linux".
- **Linux bundled toolchain**: `stage-native-toolchain.ps1` is Windows/PowerShell
  only; installed distributions ship `native-toolchain/` only for Windows x64.
- **macOS support**: not mentioned or supported anywhere.
- **Windows ARM64 / 32-bit**: only x64 is addressed
  (`installer/Nova.iss` Architecture x64, release asset name `*-windows-x64.zip`).
- **WebAssembly target**: none.
- **Roblox/Luau target is a narrow UI subset** — not a general export target.
- **Cross-platform process/thread APIs** in the native stdlib.
- **Cross-compilation** from one host to another target is not configured.

---

## 5. Distribution-related gaps (product-level)

- No code signing (Authenticode) for `nova.exe`/installer — SmartScreen warnings.
- Installer tests are minimal; no automated end-to-end install/uninstall test.
- No automatic update check on a schedule/startup (only on request).
- GitHub API rate limits apply to unauthenticated checks (no fallback mirror).
- No checksum signing (SHA256SUMS is trust-on-first-use; HTTPS only).
- No release notes template/changelog generation.
- No version of the native toolchain (rustc) pinned/verified per release.
- `docs/` stale references reduce confidence for new users.

---

## 6. Summary of priority classification

**Genuinely important missing capabilities**
1. Portable/complete standard library in native builds (JSON, Random, Crypto,
   CSV, DateTime, HTTP/Network, Archive, Image, Logging, Process basics).
2. Function access to module state (or a clear, consistent scoping model).
3. Shared closures/real closure capture in native.
4. Tooling: formatter, LSP/diagnostics, debugger or at least `nova check`,
   test runner, build cache, REPL.
5. Constants, enums/match, inheritance or interfaces.
6. Cross-platform UI (or an honest, documented single-platform stance) and
   Linux packaging.
7. Concurrency primitives.

**Optional conveniences**
- Bitwise operators, ternary, named args, spread/rest, string slicing,
  keyword-like loop aliases (`while`), `switch` sugar, `yield` generators,
  operator overloading, doc generator, extra stdlib helpers.
