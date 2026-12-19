# Nexa v1 Production Roadmap

Rough planning horizon for a focused core team (~20–30 weeks after Phase 0). Do not advance to the next phase until exit criteria pass.

| Phase | Deliverables | Exit Criteria |
| --- | --- | --- |
| **0. Foundations** *(current)* | Workspace root, pinned Rust `1.100.1`, `clippy.toml`, `deny.toml`, `.githooks/pre-commit`, `CODEOWNERS` (`@pigeonmal`), `AGENTS.md`, `xtask`, CI | `cargo xtask check-all` and `cargo clippy --workspace --all-targets` pass cleanly |
| **1. Minimal AOT Slice** *(4–6 wks)* | Finalized `.nx` EBNF spec, `nexa-syntax` (<=64 B nodes), `nexa-hir`, `nexa-types`, `nexa-ir`, 4 primitives (`View`, `Text`, `Pressable`, `Stack`), `nexa-layout` (Taffy), Swift/Kotlin AOT emitters | Styled `.nx` counter builds AOT on iOS & Android with real UIKit/Android Views; baseline `.ipa`/`.aab` overhead measured |
| **2. Salsa, Hot Reload & Pure `.nx` Plugins** *(4–6 wks)* | `nexa-db` (`salsa >= 0.28.7`), `nexa-codegen-bytecode`, `nexa-vm`, patch-slot table, `nexa dev`, `tests/parity/` differential oracle, pure `.nx` plugins | Sub-second target hot reload without Xcode/Gradle rebuild; parity oracle matches across Swift, Kotlin, and `nexa-vm`; Miri clean on pure-Rust VM paths |
| **3. Native/Config Plugins & Perf** *(5–7 wks)* | `nexa-plugin-gen`, `nexa-config-plugins` (`nexa prebuild`), capability checks, `RecycledList`, sync `TextInput` masks, 2 reference plugins, Perfetto/Macrobenchmark & Instruments harness | Zero blank recycled rows, p95 UI-thread commit <=4 ms target on mid-tier hardware, idempotent double `prebuild`, Taffy vs. Yoga benchmark recorded |
| **4. OTA, Fingerprinting & Store Audit** *(4–6 wks)* | `nexa-ota` (OS HTTPS + Ed25519 delta payloads), plugin-aware `runtimeVersion`, commit-linked `nexa patch`, crash-loop rollback, `--min-link-percentage` (>=90% default), size budget CI gate, Guideline 2.5.2 audit | Canary patch auto-rolls back on simulated crash; native/config plugin edit changes `runtimeVersion` and blocks stale OTA delivery; `release-ota` overhead verified |
| **5. DX, LSP & v1 Stabilization** *(ongoing)* | `nexa-lsp` over `nexa-db`, `nexa plugin new`, brownfield one-screen embedding, `cargo-semver-checks`, optional on-demand `SKILL.md` playbooks | <50 ms target incremental LSP diagnostics; external sample plugin passes parity CI without editing core compiler crates |
