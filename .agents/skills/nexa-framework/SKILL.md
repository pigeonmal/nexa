---
name: nexa-framework
description: Use when changing Nexa's Rust compiler, language, typed IR, CLI, LSP, native code generators, built-in UI, or framework performance.
---

# Nexa Framework Engineering

> **Scope:** Rust framework · language · compiler · native backends

Use this guide for framework design. [AGENTS.md](../../../AGENTS.md) defines shared coding and documentation rules. For portable bytecode, OTA activation, or release qualification, start with the [runtime and release guide](../../../docs/architecture/nexa2.0-runtime-and-release.md).

## Language and component catalog

`crates/nexa-syntax/src/catalog.rs` owns the catalog: component vocabulary, argument schemas, child models, modifiers, keywords, and types. The parser owns grammar rules beyond the catalog. Keep generated [component references](../../../docs/components/) and the VS Code grammar tied to their sources; do not copy tables.

When adding or changing a component, update its `ComponentEntry` (summary, snippet, parse-checked probe) and `ComponentSchema` (arguments, children, modifiers, flags). Change the parser only when grammar changes. Keep formatter, editor tooling, examples, and tests in sync. Use the [generated documentation gates](../../../AGENTS.md#generated-documentation) to regenerate and check references.

## Typed UI and platform architecture

- For a property that can change while its native node remains mounted, carry the supported typed expression through IR, SwiftUI, Compose, and both portable hosts. Apply the property's purity and type rules. Fold constants only when the fold preserves target behavior.
- Keep a property static only when it changes native node identity/type, layout strategy, child slots, actions, or compile/build inputs. Plugin component arguments are typed expressions; packaging, permissions, resources, and host-generation options are compile-time inputs.
- Property policy is in [`nexa_ir::ui_semantics`](../../../crates/nexa-ir/src/ui_semantics.rs); its coverage gate is [`ui_property_classification`](../../../crates/nexa-compiler/tests/ui_property_classification.rs). Update these when adding built-in properties; do not copy the property list here.
- Core supports arbitrary apps: no product models, labels, storage rules, or workflows in parser, IR, compiler, backends, portable dev host, or CLI. Put shared concepts in typed target-neutral IR, resolve them in both backends, and leave product composition in `.nx`.
- Pure AOT generates typed SwiftUI/Compose without the portable runtime. Development and OTA-enabled Release hosts run verified bytecode through the shared runtime. Reuse the native primitives and preserve explicit portability diagnostics when a feature cannot yet be rendered or executed equivalently.

## Parity and hot reload

Give shared components matching behavior and visual defaults on iOS and Android using shared tokens and layout values. Document intentional native differences. Styling belongs in named component parameters; dot modifiers are behavioral and catalog-driven, not a general styling API. A catalog mapping establishes a route through the compiler, not feature or device parity.

Use the [shared runtime and hot-reload rules](../../../AGENTS.md#runtime-and-hot-reload) for watcher, revision, and rebuild boundaries. In particular, do not use a successful hot reload as evidence that a signed OTA can change the installed native contract.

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
| CLI, templates, config, cache | `crates/nexa-cli/src/{commands.rs,project.rs,config/,cache.rs,plugin_cli.rs}` |
| Portable lowering and native hosts | `crates/nexa-compiler/src/portable.rs`, `runtime/ios/portable/`, `runtime/android/portable/` |

## Verification

Use the [verification table in AGENTS.md](../../../AGENTS.md#verification) to choose the scope of Cargo checks and tests. Add a native or performance check when the change affects what it measures.

- Use the [UI parity workflow](../nexa-ui-parity/SKILL.md) for native appearance, interaction, or accessibility.
- Use the [performance workflow](../nexa-performance/SKILL.md) for hot-reload latency and Release profiles. Match the build mode and evidence to the claim.
Use argent skill to verify on real simulators when needed