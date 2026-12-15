# Agent Context Index

Agent goals: enhance/fix Nexa, create `.nx` apps, and create native plugins. Load only the references needed for the task; prefer source code and generated catalogs for accepted behavior, and use design docs for constraints not encoded in tests.

| Task | Read |
|---|---|
| Enhance/fix Nexa framework | [`architecture.md`](architecture.md), the relevant crate under `crates/`, and focused tests |
| Create a Nexa app | [`language-guide.md`](language-guide.md), [`components/README.md`](components/README.md), [`state-and-navigation.md`](state-and-navigation.md), and a nearby example |
| Create a native plugin | [`plugins.md`](plugins.md), `crates/nexa-plugin-idl/`, `crates/nexa-codegen/`, and `examples/plugins/` |
| Component syntax and explanation | [`components/README.md`](components/README.md) → generated from `crates/nexa-syntax/src/catalog.rs`; each component appears on one purpose page |
| Language types, expressions, functions | [`language-guide.md`](language-guide.md); grammar source: `crates/nexa-syntax/src/catalog.rs` |
| App setup, config, CLI | [`getting-started.md`](getting-started.md); CLI source: `crates/nexa-cli/src/` |
| State, screens, routing, lifecycle, navigation implementation | [`state-and-navigation.md`](state-and-navigation.md) |
| Compiler pipeline / backend constraints | [`architecture.md`](architecture.md); implementation: `crates/` |
| LSP and editor implementation | [`architecture.md#editor-service`](architecture.md#editor-service); implementation: `crates/nexa-lsp/`, `editors/vscode/` |
| Native plugin contracts and generation | [`plugins.md`](plugins.md); source: `crates/nexa-plugin-idl/`, `crates/nexa-codegen/` |
| Animation semantics | [`animations.md`](animations.md) |
| System / custom icons | [`system-icons.md`](system-icons.md), [`custom-icons.md`](custom-icons.md) |
| Widgets | [`widgets.md`](widgets.md) |
| Cross-platform component parity | [`../PARITY.md`](../PARITY.md), `tests/fixtures/component-parity-status.json`, `examples/component-parity/`, `runtime/` |
| Releases | [`release-checklist.md`](release-checklist.md), `scripts/version.py` |
| Roadmap and measured gates | [`status.md`](status.md) |
| Portable runtime, ABI and OTA wire contracts | [`architecture/nexa2.0-interfaces.md`](architecture/nexa2.0-interfaces.md) |

Generated references are read-only: regenerate them from their declared source and gates in the generated-documentation section of [`../AGENTS.md`](../AGENTS.md).
