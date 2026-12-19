# ADR 0001: Nexa Core Architecture, Plugin System, and Binary Size Profiles

- **Status:** Accepted (baseline for Phase 0)
- **Date:** 2026-12-19

## Context

Nexa aims to compile `.nx` UI code Ahead-of-Time (AOT) to native **Swift (UIKit)** and **Kotlin (Android View)** while supporting fast Hot Reload, optional Over-the-Air (OTA) patching, and a clean plugin ecosystem. On iOS, kernel code signing forbids downloading native machine code, third-party JIT is prohibited, and App Store Review Guideline 2.5.2 restricts remotely downloaded code to sandboxed interpreted payloads that preserve the app's reviewed purpose.

## Decision

1. **Dual-target canonical IR (`nexa-ir`) with bounded module isolation**
   - Every `.nx` screen, module, and pure `.nx` plugin lowers to an isolated IR unit with explicit typed imports/exports.
   - Emitters lower the same IR to: (a) AOT Swift (UIKit) and Kotlin (Android View), and (b) compact `nexa-vm` bytecode for Hot Reload and OTA slots.
   - Release AOT disables cross-module inlining across patch boundaries unless explicitly frozen, limiting patch blast radius (avoiding large un-link cascades on iOS).
   - Keep `nexa-codegen-bytecode` behind a backend trait so a JavaScriptCore-targeting backend remains possible if an app needs stricter alignment with Guideline 2.5.2 commentary.

2. **Two explicit release binary size profiles (`ota = false` default)**
   - **Pure AOT (`ota = false`, default):** Uses `[profile.release]` (`opt-level = 3`, `lto = "thin"`, `panic = "abort"`, `strip = "symbols"`). Ships **zero** VM, **zero** OTA client, and **zero** dev tooling. Typical framework overhead target: ~0.5–1.5 MiB (`arm64`, excluding app code/assets/third-party SDKs; to be verified on device in Phase 1).
   - **AOT + Lightweight OTA (`ota = true`, opt-in):** Uses `[profile.release-ota]` (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`). Typical framework overhead target: ~1.0–3.0 MiB total (`arm64`, to be measured in Phase 2/4).
   - Rules keeping OTA lightweight:
     - Zero parser, typechecker, or codegen shipped in mobile binaries.
     - Numeric-indexed bytecode (no runtime reflection or string lookup tables).
     - Delegate HTTPS/TLS to OS APIs (`NSURLSession` on iOS, native Android HTTP client) rather than bundling OpenSSL or `rustls`; include only minimal Ed25519 signature verification.
     - Track `.ipa` / `.aab` size and `cargo-bloat` / `cargo-llvm-lines` regressions in CI.

3. **Synchronous UI-thread rendering + off-UI worker isolation**
   - Dirty-subtree layout (`Taffy` default, optional `Yoga`), view mutations, cell recycling (`prepareForRecycle`), and controlled `TextInput` formatting execute synchronously on the UI thread (target: <=4 ms p95 on mid-tier hardware).
   - Networking, storage, decoding, cryptography, OTA downloads, and `background` plugin methods execute on worker threads.

4. **Four-tier statically linked plugin architecture**
   - `nx`: pure `.nx` plugins (AOT, hot-reloaded, OTA-patchable).
   - `native`: capability & custom view plugins with `.nxp` schema -> `nexa-plugin-gen` generates Swift/C++ interop, Kotlin/`fbjni`, and `nexa-vm` host stubs under `generated/`. Statically linked (no `dylib` loading on iOS).
   - `config`: idempotent CNG mutators (`Info.plist`, `AndroidManifest.xml`, entitlements, Gradle/SPM) with run-once history; changes bump `runtimeVersion`.
   - `tool`: host-only CLI/LSP lints and asset transforms (zero mobile runtime cost).
   - Least-privilege capabilities declared in `nexa-plugin.toml` and explicitly granted in app `nexa.toml`.
   - Deterministic `runtimeVersion` SHA-256 fingerprint covers primitives, `nexa-vm` ABI, native plugin hashes, and resolved config output.

5. **Toolchain & security floor**
   - Pin Rust `1.100.1` (`edition = "2024"`, `resolver = "3"`), `[build] warnings = "deny"` in `.cargo/config.toml`.
   - When adding Salsa in Phase 2, pin `salsa >= 0.28.7` (`RUSTSEC-2026-0308` fixed in `0.28.5`).
   - Keep hot AST/HIR/IR enums `<128` bytes (target `<=64` bytes) to reduce `memcpy` overhead.

## Consequences

- Higher initial compiler complexity (3 emitters + differential parity oracle).
- Pure AOT apps pay zero VM/OTA binary-size tax; OTA apps pay a tightly bounded, measured overhead.
- Native/config plugin updates are cleanly blocked from incompatible OTA patches via `runtimeVersion`.
