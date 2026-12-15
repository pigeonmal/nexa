---
name: nexa-framework
description: Use when changing Nexa's Rust compiler, language, typed IR, CLI, LSP, native code generators, built-in UI, or framework performance.
---

# Nexa Framework Engineering

> **Scope:** Rust framework · language · compiler · native backends

Use this guide for framework design. [AGENTS.md](../../../AGENTS.md) defines shared coding and documentation rules.

## Language and component catalog

`crates/nexa-syntax/src/catalog.rs` is the grammar source of truth: component vocabulary, argument schemas, child models, modifiers, keywords, and types. Do not copy its tables into code, docs, or skills. [`docs/components/`](../../../docs/components/) and the VS Code grammar are generated and checked by `cargo test -p nexa-syntax`.

When adding or changing a component, update its `ComponentEntry` (summary, snippet, parse-checked probe) and `ComponentSchema` (arguments, children, modifiers, flags). Change the parser only when grammar changes. Keep formatter, editor tooling, examples, tests, and generated docs in sync; regenerate with `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax`.

## Typed UI and platform architecture

- If a property can change while its native node remains mounted, accept any type-compatible `.nx` expression and carry it through typed IR, SwiftUI, Compose, and both portable hosts. Fold literals and constant expressions before code generation.
- Keep a property static only when it changes native node identity/type, layout strategy, child slots, actions, or compile/build inputs. Plugin component arguments are typed expressions; packaging, permissions, resources, and host-generation options are compile-time inputs.
- Property policy is in [`nexa_ir::ui_semantics`](../../../crates/nexa-ir/src/ui_semantics.rs); its coverage gate is [`ui_property_classification`](../../../crates/nexa-compiler/tests/ui_property_classification.rs). Update these when adding built-in properties; do not copy the property list here.
- Core supports arbitrary apps: no product models, labels, storage rules, or workflows in parser, IR, compiler, backends, portable dev host, or CLI. Put shared concepts in typed target-neutral IR, resolve them in both backends, and leave product composition in `.nx`.
- Release output is statically generated SwiftUI/Compose. The portable dev host executes typed bytecode in debug builds; built-ins must dispatch to the same native primitives used by AOT. Keep host behavior aligned without introducing product-specific switches.

## Parity and hot reload

Give shared components matching behavior and visual defaults on iOS and Android using shared tokens and layout values. Preserve intentional native differences; document any variation required by a platform constraint. Styling belongs in named component parameters; dot modifiers are behavioral and catalog-driven, not a general styling API. The catalog coverage gate checks that every built-in has AOT and portable dev host mappings.

Hot reload uses native filesystem notifications and 40 ms save coalescing. Revisions are patch sequence tokens; state and node identities remain separate. Resolve plugin roots once per host build and reuse them during ordinary reloads. Config, lockfile, plugin, native asset, or background-task changes require a host rebuild.

## Toolchain and version pins

CLI, framework crates, LSP, and VS Code extension share a version. Use `python3 scripts/version.py MAJOR.MINOR.PATCH`; CI checks with `python3 scripts/version.py --check`. Each app's tracked `.nexa-version` pins its toolchain: `nexa update` changes the user default, while `nexa upgrade [VERSION]` validates before changing the app pin. Debug builds do not switch or download installed toolchains unless `NEXA_TOOLCHAIN_ENABLE=1` is set.

## Code map

| Area | Entry points |
|---|---|
| Grammar, parser, AST | `crates/nexa-syntax/src/{catalog,parser,ast}.rs` |
| IR, UI policy, traversal | `crates/nexa-ir/src/{lib,ui_semantics,walk,capabilities}.rs` |
| Semantic lowering and optimization | `crates/nexa-compiler/src/semantic/`, `src/optimize.rs` |
| Swift / Kotlin generators | `crates/nexa-backend-{swift,kotlin}/src/generator/{components,engine}/` |
| Plugin schema / bindings | `crates/nexa-plugin-idl/src/`, `crates/nexa-codegen/src/plugin/` |
| CLI, templates, config, cache | `crates/nexa-cli/src/{commands,project,config,cache,plugin_cli}.rs` |
| Portable dev host | `runtime/ios/`, `runtime/android/` |

## Verification

Use the [verification table in AGENTS.md](../../../AGENTS.md#verification) to choose the scope of Cargo checks and tests. Add a native or performance check when the change affects what it measures.

- For a change to native appearance, interaction, or accessibility, exercise the affected behavior in AOT and portable dev host on the relevant targets. Use `argent-targets` for device setup and `argent-create-e2e` for repeatable flows; use Argent screen inspection and screenshot tools for visual checks when devices are available. Otherwise, compile both targets and note which device checks could not be run. Compare shared behavior using the [UI parity workflow](../nexa-ui-parity/SKILL.md).
- For changes to hot reload behavior, use the relevant regression test. Use [`hot-reload-aot-parity.sh`](../../../tests/hot-reload-aot-parity.sh) when the changed behavior needs a comparison with AOT output.
- For reload latency work, use [`hot-reload-latency.sh`](../../../tests/hot-reload-latency.sh) and report watcher, compile/publish, and native apply timings separately.
- For performance investigations, use `argent-profiler` and compare measurements on the same path before and after the change.
