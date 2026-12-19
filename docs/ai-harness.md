# AI Coding Agent Harness Guide (Late-2026 Practices)

Building a programming language and compiler with AI coding agents fails when rules live only as long prose or when tests flood the context window. This repo separates **concise advisory context** from **deterministic enforcement**.

## Key Empirical Lessons Applied

1. **Short `AGENTS.md` outperforms bloated manuals**
   - Keep root `AGENTS.md` under 150 lines (and chained nested files under Codex's 32 KiB budget).
   - Every command inside `AGENTS.md` must exist and run cleanly today; stale commands erode trust in all other rules.
   - Start small; add a rule only after an agent repeats a mistake *twice*. Re-test and prune dead rules after model upgrades.
   - `CLAUDE.md` is kept as a 1-line `@AGENTS.md` shim so Claude Code reads the same file regardless of remote flags or fallback rules.

2. **Test harness discipline for compilers**
   - **Never dump thousands of test lines to stdout:** print a compact summary (`OK: ...` or top few failures) and write full details to `.nexa-logs/<check>.log` with `ERROR` and reason on the same line for targeted `grep`.
   - **Provide `--fast` modes** so agents run deterministic quick subsets while iterating (models lack accurate time intuition and otherwise stall running full suites).
   - **Verification oracle over micromanagement:** once Phase 2 starts, `tests/parity/` compares serialized UI mutation streams and layout frames across Swift AOT, Kotlin AOT, and `nexa-vm`. Any divergence fails automatically.

3. **Deterministic gates over prose**
   - Prose says "don't write huge files" or "don't edit `generated/`"; `xtask`, `.githooks/pre-commit`, `clippy.toml`, `[build] warnings = "deny"`, and CI actually block it.
   - Optional Claude Code users can wrap the exact same `cargo xtask` checks in `.claude/settings.json` `PreToolUse` / `Stop` hooks (remembering that **`exit 2`** hard-blocks in Claude Code, whereas `exit 1` is non-blocking).

4. **Repository security**
   - Protect `AGENTS.md`, `CLAUDE.md`, `.githooks/`, `.github/`, `Cargo.toml`, `Cargo.lock`, and `xtask/` via `.github/CODEOWNERS` (`@pigeonmal`).
   - Never run coding agents inside untrusted directories.
   - Avoid stray legacy rule files (`.cursorrules`, `.windsurfrules`, `.clinerules`, `AGENT.md`) — `cargo xtask check-agent-config` flags them so tools do not silently shadow `AGENTS.md`.
