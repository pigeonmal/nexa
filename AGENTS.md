# Nexa Agent Guide

> **Scope:** Repository-wide guidance · Rust workspace · Nexa

Agent goals: enhance or fix Nexa, create `.nx` apps, and create native plugins. Nexa compiles declarative apps ahead of time into native SwiftUI and Jetpack Compose. Pure AOT builds stay statically typed and free of a bundled interpreter; OTA-enabled hosts embed the shared portable runtime (the same engine used by development), and plugins use typed `.nxid` contracts.

## Workspace

| Crate | Responsibility |
|---|---|
| `nexa-syntax` | Lexer, parser, AST, language catalog |
| `nexa-diagnostics` | Source spans and diagnostics |
| `nexa-ir` | Typed, platform-neutral IR and shared UI semantics |
| `nexa-compiler` | Semantic analysis, validation, optimization, portable lowering |
| `nexa-bytecode` / `nexa-program` / `nexa-vm` | Portable instruction set, `.nxb` program format, verifier and VM |
| `nexa-runtime-ffi` | Shared C ABI consumed by Swift and Kotlin hosts |
| `nexa-updates` | Signed OTA bundles, TUF, `InstallStore`, recovery ledger |
| `nexa-dev-protocol` / `nexa-dev-server` | Hot-reload wire frames and development server |
| `nexa-plugin-idl` / `nexa-codegen` / `nexa-plugin-compiler-api` | Plugin contracts and native bindings |
| `nexa-backend-swift` / `nexa-backend-kotlin` | SwiftUI / Compose generation |
| `nexa-icon-font` | Icon font generation |
| `nexa-lsp` / `nexa-cli` | Editor support / command line |
| `nexa-testkit` | Test-only shared helpers; no runtime dependencies |

Dependency flow: syntax → compiler → IR → both backends → CLI; IR → portable lowering → program/bytecode → VM/FFI; plugin IDL → codegen → both backends; updates → runtime FFI; dev-protocol → dev-server → CLI; syntax/compiler → LSP. `nexa-testkit` is a dev-dependency. `plugins/` is a submodule for [`nexa-plugins`](https://github.com/pigeonmal/nexa-plugins); clone with `--recurse-submodules` and do not commit submodule changes here. Plugin scaffolding and checks belong in that repository.

### Runtime and hot reload

- Development and OTA share the portable runtime (`nexa-vm` through `nexa-runtime-ffi`); pure AOT releases contain no VM, dev or update artifacts. Route built-ins through the same native primitives in AOT and the portable host, preserving compatible app state across ordinary updates.
- Watch with native filesystem notifications; coalesce saves for 40 ms. Do not poll or fingerprint the project tree.
- Portable program revisions are patch sequence tokens; keep state and node identities separate. Do not hash source or plugin trees for revisions.
- Resolve plugin roots at startup and reuse them until a host rebuild. Config, lockfile, plugin, native asset, and background-task changes require rebuilding the host.

## Coding invariants

- Keep properties, arguments, and results statically typed in IR. Generated code must not use reflection, `AnyMap`, or untyped parameter maps.
- Return structured `Result` errors on user compilation paths; propagate with `?` and never `unwrap()` there.
- Avoid generated UI type erasure: no `AnyView` in hot paths or virtualized Swift lists; use specialized generic views. Use Kotlin primitive state APIs (`mutableIntStateOf`, `mutableLongStateOf`, `mutableDoubleStateOf`) instead of boxed state.
- Maintain one canonical path. Remove retired syntax, flags, shims and workflows once callers, fixtures and documentation use the current path. Do not retain duplicate implementations just in case. A documented installed-host compatibility contract, migrations for supported data, and last-known-good recovery are active behavior, not obsolete code. Retire a supported format only with an explicit compatibility cutoff and deployment plan.
- Use one canonical spelling and form for each language feature. App, screen, and component declarations own state, lifecycle hooks, and rendered nodes. Hooks use lower camel case (`onAppear`, `onDisappear`, `onFocus`, `onBlur`, `onActive`, `onInactive`, `onBackground`). Update parser, formatter, editor tooling, tests, examples, and docs together; reject old syntax with a diagnostic pointing to the canonical form.
- Keep component APIs small and typed, with native defaults. Route shared parameters through IR, both AOT backends, and both portable hosts; cover defaults and custom values on both platforms.
- For a cross-platform UI mismatch, establish which behavior is intended and identify the first divergent layer before editing. Preserve the platform that matches the request, change the faulty path, and verify the same inputs and defaults across AOT and the portable host.
- For UI changes that affect appearance or interaction, use the relevant Argent skills when devices are available; exercise both platforms and compare the same screen state. Otherwise, compile both targets and note which device checks could not be run.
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

Use the relevant Argent skills for device setup (`argent-targets`), UI checks and screenshots, repeatable e2e flows (`argent-create-e2e`), design variants (`argent-lens`), or performance profiling (`argent-profiler`).

For OTA, VM, rendering parity, or Release work, start with
[runtime and release engineering](docs/architecture/nexa2.0-runtime-and-release.md).
It maps symptoms to source files and existing diagnostics and separates checks
of the compiler, the hosts, and physical-device behavior.

## Verification

Choose the smallest check that covers the change. Route Cargo commands through `python3 scripts/cargo-safe.py`.

Use `python3 scripts/check-changed.py --dry-run` to see which Rust crates a
local diff selects. To run one focused test loop, use
`python3 scripts/check-changed.py --crate nexa-vm --lib-tests --filter state_only_batch`
or choose a named integration target with `--test <name>`. Check that a filter
matched tests. This does not cover dependent crates or native Release gates;
use the matrix below for broader changes.

| Change | Check |
|---|---|
| Docs or Git only | Review the diff; `make docs` when generated references may move. |
| Focused code | `python3 scripts/cargo-safe.py check -p <crate>`; run a focused `test` when behavior needs coverage. |
| Shared Rust change | `make test-fast` (`python3 scripts/test-workspace-parallel.py --tier fast`) |
| Full verification | `make test-full` (`python3 scripts/test-workspace-parallel.py --tier full`) |
| Native hosts | `make ios` (`check-ios-portable`, `check-ios-updates`) and `make android` (host JVM gate); use Argent skills when devices are available. |
| Release | `make verify`, then the [release gates](docs/release-checklist.md). |

`make verify` runs `fmt`, workspace `clippy`, the generated-documentation gate and the fast test tier. `make check`, `make docs`, `make test-full`, `make ios` and `make android` are the remaining canonical entry points.

Use one persistent `target/` directory per checkout; do not make per-run targets or overlapping builds. Dev and test profiles disable debug symbols and incremental compilation. The Cargo wrapper checks target size before and after builds, cleans above 10 GiB, and blocks if cleanup fails or usage remains above 20 GiB. Run `python3 scripts/cargo-safe.py status` to see current usage.

### Generated documentation

Generate and gate references that repeat code-owned data. Keep renderers and authored summaries beside their source data; do not infer or synthesize prose. Component entries come from the catalog's summary and schema, with each component assigned to one purpose page. Fence partial output with `<!-- nexadoc:begin NAME -->` / `<!-- nexadoc:end NAME -->`; test with `nexa_testkit::assert_region` or `assert_snapshot`. Regenerate with `NEXA_UPDATE_SNAPSHOTS=1`; `nexa_testkit::docs` serializes file updates. Plugin-manifest gates must skip when the `plugins/` submodule is absent.

| Published data | Source | Gate |
|---|---|---|
| `docs/components/*.md`, VS Code grammar | `nexa_syntax::catalog` | `python3 scripts/cargo-safe.py test -p nexa-syntax` |
| `docs/system-icons.md` catalog | `nexa_ir::system_icons::SHARED_ICONS` | `python3 scripts/cargo-safe.py test -p nexa-ir --test system_icon_docs` |
| Root README plugin index | `plugins/*/plugin.config.nx` | `python3 scripts/cargo-safe.py test -p nexa-cli --test plugin_reference` |
| Getting-started config and CLI tables | `ProjectConfig`, CLI tables | `python3 scripts/cargo-safe.py test -p nexa-cli --test project_config_reference` (CLI matrix uses same gate) |
| Language scalar types | Swift/Kotlin type mappings | `python3 scripts/cargo-safe.py test -p nexa-cli --test language_reference` |

### Temporary directories in tests

Never derive temporary names from a clock: timestamp collisions plus `create_dir_all` can make concurrent tests share and delete each other's files. Use `nexa_testkit::TempDir::new("name")` for an existing scratch directory or `VacantDir::new("name")` when the consumer needs a nonexistent path; both clean up on drop. This is dev-dependency-only. Production code must use an equivalent local guard (see `crates/nexa-cli/src/audit/native.rs`). After changing temp-directory creation, run `python3 scripts/cargo-safe.py test -p nexa-testkit -- --ignored` (36,000-claim collision gate).

## Agent documentation

- The root `README.md` is the human-facing project overview. The VS Code extension README is also human-facing because it documents an editor product; other first-party docs are agent context. Optimize agent references for retrieval and implementation: concise facts, invariants, source-of-truth links, and relevant gates.
- Remove marketing, beginner walkthroughs, repeated introductions/quick starts, and tables duplicated by generated references. Include code only when it clarifies syntax or behavior.
- Preserve exact API, grammar, defaults, and constraints when agents need them; generate code-owned catalogs and follow the generated-documentation rules above. Keep useful native mapping, threading, ownership, and performance facts.
- Dated audits and proposals are historical evidence, not current requirements; verify findings against current source and tests.
- Before deleting a doc, check references and move unique, current information to its canonical home. Leave submodules and third-party notices unchanged.
