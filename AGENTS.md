# Nexa Agent Instructions

Nexa is a Rust compiler workspace + mobile runtime (`.nx` -> AOT Swift/UIKit & Kotlin/Android View, plus lightweight `nexa-vm` bytecode for Hot Reload and optional OTA).

## Workflow
1. Scope first: state assumptions before editing. If a task spans >1 crate or >5 files, propose a split plan and wait.
2. Minimal code only: no speculative traits, flags, or abstractions for single-use code.
3. Surgical diffs: change only lines required by the task. Do not reformat or refactor adjacent code.
4. Keep output concise: run `--fast` checks while iterating; read `.nexa-logs/` only when a summary fails.
5. Verify before finishing: run the matching command below and quote its exact output.

## Real Commands (Verified in This Repo)
- Build & lint: `cargo check --workspace --all-targets && cargo clippy --workspace --all-targets`
- Format check: `cargo fmt --all --check`
- Fast hygiene (pre-commit): `cargo xtask check-size --fast && cargo xtask check-diff --staged`
- Full foundations gate: `cargo xtask check-all`
- Individual gates: `cargo xtask check-size`, `cargo xtask check-agent-config`, `cargo xtask check-layout`, `cargo xtask check-diff`

## Hard Boundaries
- File sizes: soft target `<=350` lines; hard failure at `500` lines (`.rs`, `.swift`, `.kt`, `.nx`).
- Diff budget: `<=300` changed lines and `<=5` files per commit/PR (override only by human: `NEXA_ALLOW_LARGE_DIFF=1`).
- Never hand-edit `**/generated/**` or bypass `.githooks/pre-commit` (`--no-verify`).
- Never use `unwrap()`, `expect()` (avoid in runtime/compiler), indexing (`xs[i]`), or `unsafe` outside documented FFI shims in `nexa-vm` / `nexa-runtime-core`.
- Layering: `nexa-codegen-*` must never depend on `salsa` or `nexa-db`. Core crates in `crates/` must never depend on `plugins/nexa-plugin-*`.
- Every workspace crate must declare `[lints] workspace = true`.
- When adding `salsa`, pin `>=0.28.7` (`RUSTSEC-2026-0308` fixed in `0.28.5`).
- Binary size: AOT-only (`ota = false`) is the default; keep `nexa-vm` and `nexa-ota` free of parser/codegen/OpenSSL deps.
- Language design: prefer explicit over implicit; async uses postfix `f().await` / `f().await?`. Check `docs/adr/0002-error-handling-and-syntax-status.md` before writing grammar/parser code; do not invent unapproved syntax.
- Git: stage explicit paths (`git add <file>`); never run `git add -A`, `git reset --hard`, or `git push --force`.

## Deeper References (Read Only When Relevant)
- Architecture, plugins & release binary size: `docs/adr/0001-core-architecture.md`
- Decided vs open `.nx` syntax & error handling: `docs/adr/0002-error-handling-and-syntax-status.md`
- Roadmap & exit gates: `docs/plans/nexa-v1-roadmap.md`
- AI agent harness & oracle rules: `docs/ai-harness.md`

## Rule Maintenance
Keep this file under 150 lines (and all chained `AGENTS.md` files under 32 KiB combined). Add a rule only when an agent repeats a mistake twice; delete obsolete rules after model upgrades.
