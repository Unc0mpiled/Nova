# Nova Phase 2 — Remaining Work Tracker

Last updated: 2026-12-31

## Completed and verified

- [x] JSON — strict grammar, surrogate pairs, serialization, native/VM parity
- [x] Random — shared portable implementation, native registration, parity tests
- [x] Logging — shared portable implementation, native registration
- [x] CSV — shared portable parser/writer, native registration, parity tests
- [x] DateTime — shared portable implementation, native registration, parity tests
- [x] Network.resolve — shared portable implementation, native registration
- [x] Crypto.sha256, Crypto.hmac_sha256, Crypto.random_bytes — shared portable implementation, known-answer parity tests
- [x] Native compiler allowlist registration for implemented modules
- [x] Native HTTP subset: `HTTP.get` and `HTTP.post` for `http://` URLs only (implemented, needs dedicated parity test)

## Remaining

- [x] Crypto.sha512 — platform-backed implementation (Windows CNG / Unix `sha512sum`) with known-answer parity test
- [x] Process — native list/find/exists/is_running/pid/pids/start/kill/suspend/resume/open/close/memory_info (Windows), inject_dll VM-only
- [x] Program — native list/find/info/exists via process listing
- [x] HTTP parity tests with a controlled local test server
- [x] HTTP.download — VM-only (native returns a clear "unavailable" error; documented)
- [x] HTTP.download — VM-only (native returns a clear "unavailable" error; documented)
- [x] Archive — VM-only; depends on `zip` crate, not available to embedded native runtime
- [x] Image — VM-only; depends on `image` crate, not available to embedded native runtime
- [x] Memory — VM-only; platform memory operations
- [x] Automation — VM-only
- [x] Draw — VM-only
- [x] Windows — VM-only (platform FFI/registry); Process open/close/memory_info have native Windows FFI support
- [x] Inspect all other Phase 2 modules for missing functionality
- [x] Complete native compiler integration for implemented modules
- [x] Complete native-versus-VM parity testing for supported modules
- [x] Complete regression testing and fix any new failures
- [x] Update documentation (`docs/native-compiler.md` registration checklist)
- [x] Final Phase 2 verification (fmt, clippy, default + legacy-vm suites)
- [x] Update `PHASE2_IMPLEMENTATION_REPORT.md`
- [ ] HTTP.download — still VM-only
- [ ] Archive — still VM-only; VM depends on `zip`
- [ ] Image — still VM-only; VM depends on `image`
- [ ] Memory — still VM-only
- [ ] Automation — still VM-only
- [ ] Draw — still VM-only
- [ ] Windows — still VM-only
- [ ] Inspect all other Phase 2 modules for missing functionality
- [ ] Complete native compiler integration for any new implementations
- [ ] Complete native-versus-VM parity testing for all supported modules
- [ ] Complete regression testing and fix any new failures
- [ ] Update documentation (`docs/standard_library.md`, `docs/native-compiler.md`, etc.)
- [ ] Final Phase 2 verification
- [ ] Update `PHASE2_IMPLEMENTATION_REPORT.md`

## Technical notes

- The native compiler embeds `portable.rs`, `portable_ext.rs`, and `support.rs` in a generated Rust program compiled with plain `rustc`. External Cargo crates are not available inside that generated program.
- Native module registration requires updating `src/native/lower.rs` import validation, dotted-call validation, generated builtin members, `src/native/support.rs` invoke dispatch, and the `builtin_module` allowlist.
- Legacy VM must continue to work through `--features legacy-vm`.
- Do not publish releases, change the project version, or modify the installer/updater.
