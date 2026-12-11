# Nexa Agent Guide

> **Scope:** Repository-wide guidance · Rust workspace · Nexa

Agent goals: enhance or fix Nexa, create `.nx` apps, and create native plugins. Nexa compiles declarative apps ahead of time into native SwiftUI and Jetpack Compose; generated apps stay statically typed and free of a bundled interpreter, while plugins use typed `.nxid` contracts.

## Workspace

| Crate | Responsibility |
|---|---|
| `nexa-syntax` | Lexer, parser, AST, language catalog |
| `nexa-diagnostics` | Source spans and diagnostics |
| `nexa-ir` | Typed, platform-neutral IR and shared UI semantics |
| `nexa-compiler` | Semantic analysis, validation, optimization |
| `nexa-plugin-idl` / `nexa-codegen` | Plugin contracts and native bindings |
| `nexa-backend-swift` / `nexa-backend-kotlin` | SwiftUI / Compose generation |
| `nexa-lsp` / `nexa-cli` | Editor support / command line |
| `nexa-testkit` | Test-only shared helpers; no runtime dependencies |

Dependency flow: syntax → compiler → IR → both backends → CLI; plugin IDL → codegen → both backends; syntax/compiler → LSP. `nexa-testkit` is a dev-dependency. `plugins/` is a submodule for [`nexa-plugins`](https://github.com/pigeonmal/nexa-plugins); clone with `--recurse-submodules` and do not commit submodule changes here. Plugin scaffolding and checks belong in that repository.

### Dev hot reload

- DevRuntime is debug-only; releases remain AOT-generated native code. Route built-ins through the same native primitives in AOT and DevRuntime, preserving compatible app state across ordinary updates.
- Watch with native filesystem notifications; coalesce saves for 40 ms. Do not poll or fingerprint the project tree.
- Dev IR revisions are patch sequence tokens; keep state/node identities separate. Do not hash source or plugin trees for revisions.
- Resolve plugin roots at startup and reuse them until a host rebuild. Config, lockfile, plugin, native asset, and background-task changes require rebuilding the host.

## Coding invariants

- Keep properties, arguments, and results statically typed in IR. Generated code must not use reflection, `AnyMap`, or untyped parameter maps.
- Return structured `Result` errors on user compilation paths; propagate with `?` and never `unwrap()` there.
- Avoid generated UI type erasure: no `AnyView` in hot paths or virtualized Swift lists; use specialized generic views. Use Kotlin primitive state APIs (`mutableIntStateOf`, `mutableLongStateOf`, `mutableDoubleStateOf`) instead of boxed state.
- Use one canonical spelling and form for each language feature. App, screen, and component declarations own state, lifecycle hooks, and rendered nodes. Hooks use lower camel case (`onAppear`, `onDisappear`, `onFocus`, `onBlur`, `onActive`, `onInactive`, `onBackground`). Update parser, formatter, editor tooling, tests, examples, and docs together; reject old syntax with a diagnostic pointing to the canonical form.
- Keep component APIs small and typed, with native defaults. Route shared parameters through IR, both AOT backends, and both DevRuntimes; cover defaults and custom values on both platforms.
- For a cross-platform UI mismatch, establish which behavior is intended and identify the first divergent layer before editing. Preserve the platform that matches the request, change the faulty path, and verify the same inputs and defaults across AOT and DevRuntime.
- Keep scaffolding deterministic and idempotent. Preserve explicit error handling and zero-cost native plugin ownership/buffer contracts.

## Skill routing

Use the focused guide when the task fits; shared rules and verification remain here.

| Work | Skill | Main area |
|---|---|---|
| Build/edit `.nx` apps | [`nexa-app`](.agents/skills/nexa-app/SKILL.md) | `examples/`, `docs/language-guide.md`, `docs/components/` |
| Compiler, IR, CLI, LSP, backends | [`nexa-framework`](.agents/skills/nexa-framework/SKILL.md) | `crates/`, `docs/architecture.md` |
| SwiftUI / Swift concurrency | [`nexa-swift-expert`](.agents/skills/nexa-swift-expert/SKILL.md) | Swift backend and upstream guides |
| Compose / Kotlin concurrency | [`nexa-kotlin-expert`](.agents/skills/nexa-kotlin-expert/SKILL.md) | Kotlin backend and upstream guides |
| Native plugins | [`nexa-plugin`](.agents/skills/nexa-plugin/SKILL.md) | `nexa-plugin-idl`, `nexa-codegen`, `docs/plugins.md` |
| Runtime / memory performance | [`nexa-performance`](.agents/skills/nexa-performance/SKILL.md) | Backends, `.agents/learnings.md`, architecture docs |
| Cross-platform UI parity | [`nexa-ui-parity`](.agents/skills/nexa-ui-parity/SKILL.md) | parity examples, fixtures, backends, `runtime/` |

## Verification

Choose the smallest check that covers the task.

| Situation | What to run |
|---|---|
| Prose, agent instructions, or Git operations only | Review the diff and relevant links or Git status. If code-owned reference data or generated output changed, run its gate below. |
| Focused code change | Run the smallest test that exercises the affected behavior, for example `cargo test -p <crate> --test <suite> <filter>`. Use `cargo check -p <crate> --all-targets` when you only need compile feedback. |
| Shared change with effects beyond the focused tests | Run `python3 scripts/test-workspace-parallel.py --tier fast` after the changes are in place. It builds the workspace and defers selected expensive native and cross-target cases. Run any deferred case directly if the change affects it. |
| Workspace-wide changes to dependencies, builds, or the test runner, or a request for full verification | Run `python3 scripts/test-workspace-parallel.py --tier full` or `cargo test --workspace` once on the final changes. |
| Release verification | Run `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`, one full suite, and the applicable [release gates](docs/release-checklist.md). |

For lint changes, run Clippy on the affected crate or workspace. The full suite includes integration tests and doctests and covers the fast tier. CI retains full integration and doctest coverage. Reuse an existing Cargo target directory (for example `CARGO_TARGET_DIR=/tmp/nexa-verification-target`) and keep its build artifacts. Use `--locked` when `Cargo.lock` must stay fixed.

### Generated documentation

Generate and gate references that repeat code-owned data. Keep renderers and authored summaries beside their source data; do not infer or synthesize prose. Component entries come from the catalog's summary and schema, with each component assigned to one purpose page. Fence partial output with `<!-- nexadoc:begin NAME -->` / `<!-- nexadoc:end NAME -->`; test with `nexa_testkit::assert_region` or `assert_snapshot`. Regenerate with `NEXA_UPDATE_SNAPSHOTS=1`; `nexa_testkit::docs` serializes file updates. Plugin-manifest gates must skip when the `plugins/` submodule is absent.

| Published data | Source | Gate |
|---|---|---|
| `docs/components/*.md`, VS Code grammar | `nexa_syntax::catalog` | `cargo test -p nexa-syntax` |
| `docs/system-icons.md` catalog | `nexa_ir::system_icons::SHARED_ICONS` | `cargo test -p nexa-ir --test system_icon_docs` |
| Root README plugin index | `plugins/*/plugin.config.nx` | `cargo test -p nexa-cli --test plugin_reference` |
| Getting-started config and CLI tables | `ProjectConfig`, CLI tables | `cargo test -p nexa-cli --test project_config_reference` (CLI matrix uses same gate) |
| Language scalar types | Swift/Kotlin type mappings | `cargo test -p nexa-cli --test language_reference` |

### Temporary directories in tests

Never derive temporary names from a clock: timestamp collisions plus `create_dir_all` can make concurrent tests share and delete each other's files. Use `nexa_testkit::TempDir::new("name")` for an existing scratch directory or `VacantDir::new("name")` when the consumer needs a nonexistent path; both clean up on drop. This is dev-dependency-only. Production code must use an equivalent local guard (see `crates/nexa-cli/src/audit/native.rs`). After changing temp-directory creation, run `cargo test -p nexa-testkit -- --ignored` (36,000-claim collision gate).

## Agent documentation

- The root `README.md` is the human-facing project overview. The VS Code extension README is also human-facing because it documents an editor product; other first-party docs are agent context. Optimize agent references for retrieval and implementation: concise facts, invariants, source-of-truth links, and relevant gates.
- Remove marketing, beginner walkthroughs, repeated introductions/quick starts, and tables duplicated by generated references. Include code only when it clarifies syntax or behavior.
- Preserve exact API, grammar, defaults, and constraints when agents need them; generate code-owned catalogs and follow §5.1. Keep useful native mapping, threading, ownership, and performance facts.
- Dated audits and proposals are historical evidence, not current requirements; verify findings against current source and tests.
- Before deleting a doc, check references and move unique, current information to its canonical home. Leave submodules and third-party notices unchanged.
