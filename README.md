# Nexa (Phase 0 Foundations)

Foundational workspace for **Nexa** — a Rust-built cross-platform mobile framework compiling `.nx` files to native **Swift (UIKit)** and **Kotlin (Android View)** Ahead-of-Time, with a bounded `nexa-vm` bytecode path for Hot Reload and optional lightweight OTA updates, plus a four-tier plugin system.

## Quick Setup

```sh
git init
git config core.hooksPath .githooks
cargo xtask check-all
cargo clippy --workspace --all-targets
```

## Layout

| Path | Purpose |
| --- | --- |
| `.cargo/config.toml` | Cargo `warnings = "deny"` and `cargo xtask` alias |
| `Cargo.toml` | Workspace root (`edition = "2024"`, `resolver = "3"`, lints, `release` & `release-ota` profiles) |
| `rust-toolchain.toml` | Pinned Rust `1.100.1` toolchain with `clippy` and `rustfmt` |
| `clippy.toml` | Function-line, complexity, and enum-size thresholds |
| `deny.toml` | Starter `cargo-deny` policy (advisories, licenses, bans, sources) |
| `.githooks/pre-commit` | Fast secret, `generated/`, diff-budget, file-size, and format checks |
| `.github/CODEOWNERS` | Protects agent rules, hooks, CI, and lockfiles (`@pigeonmal`) |
| `xtask/` | Zero-dependency Rust automation (`check-size`, `check-diff`, `check-layout`, `check-agent-config`, `check-all`) |
| `AGENTS.md` / `CLAUDE.md` | Single-source concise instructions for AI coding agents |
| `docs/` | ADRs, v1 roadmap, and AI harness notes |
| `crates/`, `plugins/`, `runtime/`, `tests/` | Placeholders ready for Phase 1+ |
