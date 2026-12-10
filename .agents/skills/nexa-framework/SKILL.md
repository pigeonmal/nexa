---
name: nexa-framework
description: "Use when changing the Nexa Rust compiler, language, typed IR, CLI, native Swift or Kotlin code generators, core UI components, build workflow, or performance architecture."
---

# Nexa Framework Engineering

Routing map and non-negotiable invariants for the Rust compiler and both AOT backends.

## Rule 1: the catalog is the grammar

`crates/nexa-syntax/src/catalog.rs` is the single source of truth for the accepted language:
component vocabulary, argument schemas, child models, dot modifiers, keywords, and types.
`docs/syntax-audit.md` and `editors/vscode/syntaxes/nexa.tmLanguage.json` are generated from it
and asserted byte-for-byte by `cargo test -p nexa-syntax`.

When you add or change a component:

1. Add the `ComponentEntry` (vocabulary, summary, snippet, parse-checked `probe`) and the
   `ComponentSchema` (arguments, children, modifiers, flags).
2. Update the parser if the grammar really changed.
3. Run `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-syntax` and commit the regenerated files.

Never hand-edit `docs/syntax-audit.md`. Never restate the catalog into a skill, doc, or comment —
point at it. A copied table has no compiler behind it and will drift.

## Rule 1a: keep one canonical syntax

Nexa accepts one spelling and one form for each language feature. App, screen, and component
declarations own their state, scope-level lifecycle hooks, and rendered UI nodes directly.
Lifecycle hooks use lower camel case (`onAppear`, `onDisappear`, `onFocus`, `onBlur`, `onActive`,
`onInactive`, `onBackground`) at the owning declaration's top level. Update the catalog, parser,
formatter, editor tooling, tests, examples, and documentation together; superseded syntax must
produce a clear diagnostic that points to the canonical form.

## Rule 2: generated documentation is generated

Any Markdown table restating a machine-readable source of truth is rendered from that source and
gated by a test. `nexa_testkit::docs` provides `assert_snapshot` (whole file) and `assert_region`
(`<!-- nexadoc:begin NAME -->` fenced span, prose around it stays hand-written).

| Published table | Source of truth | Gate |
|---|---|---|
| `docs/syntax-audit.md` | `nexa_syntax::catalog` | `cargo test -p nexa-syntax` |
| `docs/system-icons.md#3-catalog-of-shared-icons` | `nexa_ir::system_icons::SHARED_ICONS` | `-p nexa-ir --test system_icon_docs` |
| `README.md#official-native-plugins`, `docs/plugins.md` (3 tables) | `plugins/*/plugin.config.nx` | `-p nexa-cli --test plugin_reference` |
| `docs/getting-started.md#configuration-options-reference` | `ProjectConfig::from_defaults` | `-p nexa-cli --test project_config_reference` |
| `docs/getting-started.md#cli-command-matrix` | the CLI's command and flag tables | same |
| `docs/language-guide.md#primitive-scalar-types` | `swift_type` / `kotlin_type` | `-p nexa-cli --test language_reference` |
| `docs/architecture-audit.md` newest row | `cache::CACHE_VERSION` | `-p nexa-cli --test cache_audit` |

Put each `render_*` in the crate that owns the data. Never generate prose: an editorial column
lives in a `&'static` table next to the code, with a test that fails when a real item has no entry.
CI runs these gates in the `docs` job.

## Rule 3: toolchain versions move together

The Nexa CLI, Rust framework crates, LSP, and VS Code extension share one release version. Use
`python3 scripts/version.py MAJOR.MINOR.PATCH` to update the workspace, Cargo lockfile, extension
manifest and extension README together. CI runs `python3 scripts/version.py --check` to reject
drift. App versions in `nexa.config.nx`, plugin package versions, and third-party dependency
versions have their own lifecycle.

To publish, commit the versioned release on `main`, push it, wait for CI, then run
`./scripts/publish-release.sh`. The script requires a clean working tree and verifies that the
release commit matches `origin/main` before pushing the version tag. The release workflow packages
the CLI and VS Code extension together and lists every commit subject and body since the previous
version tag in the GitHub release log.

Every app uses the exact version in its tracked `.nexa-version` file. New scaffolds write the
current version; the first command in a legacy unpinned app records the selected toolchain.
`nexa update` changes only the user-wide default. `nexa upgrade [VERSION]` checks the candidate
with `nexa check --locked` and changes the app pin only after validation succeeds. Do not silently
rewrite app pins during an ordinary framework release.

Release binaries select project pins automatically. Debug binaries stay isolated from the user's
installed toolchains unless `NEXA_TOOLCHAIN_ENABLE=1` is set, so framework development and tests do
not unexpectedly download or switch compiler versions.

## Typed UI values are dynamic by default

Do not keep a value static just because a component currently has a literal-only
lowering. If a property can change while the same native node remains mounted,
accept any type-compatible `.nx` expression and carry it through the shared
typed IR, SwiftUI, Compose, and both DevRuntimes. Fold literals and constant
expressions before code generation so they keep the direct native output and
add no runtime evaluation.

The audited built-in property policy lives in
[`nexa_ir::ui_semantics`](../../../crates/nexa-ir/src/ui_semantics.rs), with the
catalog coverage gate in
[`ui_property_classification`](../../../crates/nexa-compiler/tests/ui_property_classification.rs).
Update that source of truth when adding a built-in property; do not copy its
property list into this skill. Keep static only choices that change native node
identity, type, layout strategy, child slots, actions, or compile/build inputs.
Native plugin component arguments remain typed expressions; plugin packaging,
permissions, resources, and host-generation options remain compile-time inputs.

## Non-negotiable invariants

- **No runtime reflection or boxing.** No `AnyMap`, untyped parameter maps, or string-keyed member
  lookup in generated output.
- **No `unwrap()` on a user compilation path.** Return `Result<T, CompileError>`; a user's `.nx`
  file must never panic the compiler.
- **No `AnyView` in Swift release view trees** or virtualized list cells. Specialize with generic
  parameters (`NexaSectionedList<RowContent: View, HeaderContent: View = EmptyView>`).
- **No boxed primitive state in Kotlin.** Use `mutableIntStateOf`, `mutableDoubleStateOf`,
  `mutableLongStateOf` — not `mutableStateOf<Double>`.
- **Deterministic scaffolding.** CLI templates and generated projects must be idempotent: the same
  input produces byte-identical output.

## Cross-platform parity is the default

Every new or changed shared feature and component must have matching behavior and visual defaults
on iOS and Android without the app author having to request parity. Use shared design tokens and
layout values, then compare the SwiftUI and Compose output (and both DevRuntime hosts when they
render the feature). Add a platform-specific variation only when the app author explicitly asks
for it or a native constraint requires it; document that difference and keep its effect narrow.

Keep visual styling in named component parameters. Dot modifiers are not a styling API; do not add
`.padding()`, `.fontSize()`, or similar style chains to the grammar. Keep documented behavioral
dot modifiers catalog-driven. Change the syntax catalog and parser together, add
acceptance/rejection tests, and regenerate syntax documentation from the catalog.

### Simulator verification with Argent

The repository configures Argent's MCP server in `.codex/config.toml` and keeps its focused
simulator, emulator, screenshot-diff, and UI-flow skills under `.agents/skills/argent-*`. For a
visible component or backend change, use Argent to inspect the same screen on iOS and Android,
exercise the relevant controls, and capture comparable screenshots after rebuilding both targets.
Use accessibility trees for element and interaction checks, and screenshot diffs for stable visual
comparisons. Treat screenshots as evidence alongside native behavior checks; preserve intentional
platform-native controls, bottom bars, and glass UI. Use the `nexa-app` skill's **Visual QA with
Argent** workflow for the full paired-device loop.

## Development hot reload

- Built-in components must route both AOT generation and DevRuntime dispatch through the same
  platform-native primitives. Keep `.nx` syntax and component parameters shared; parity must not
  require app-specific flags.
- Keep the interpreter responsible for dynamic IR, expressions, actions, and state. It should
  dispatch built-in nodes to those primitives instead of carrying a second copy of component
  layout, styling, control, or presentation behavior. Dev hosts include the full primitive set so
  adding a built-in component does not require rebuilding the host; Release remains statically
  generated SwiftUI and Jetpack Compose.
- `nexa dev` compiles changed `.nx` sources into typed dev modules and publishes them to the
  running host, preserving compatible state. This interpreter path is debug-only; release apps
  remain statically generated SwiftUI and Jetpack Compose.
- Use native filesystem notifications for source watching and coalesce editor save bursts for
  40 ms. Do not poll or fingerprint the whole project tree on every watcher cycle.
- Dev IR revision values are patch sequence tokens; stable state and node identities are
  separate. Do not hash source or plugin trees to create an ordinary reload revision.
- Resolve plugin roots at dev startup and reuse them during ordinary reloads. Refresh them when
  rebuilding the host. Project configuration, lockfile, plugin, native asset, and background
  task changes require a host rebuild because they affect native code or OS-managed handlers.

### Validate rendering parity and reload latency

- Require a catalog coverage gate proving every built-in has both an AOT and DevRuntime mapping.
- Compare AOT and DevRuntime on the same simulator/emulator. Compare accessibility roles, labels,
  actions, and frames as well as screenshots with system-owned status/navigation areas masked;
  exercise text entry, switches, scrolling, tabs, toolbars, and sheets. iOS and Android may keep
  native differences; the parity target is within each platform.
- Run the paired fixture in [`tests/hot-reload-aot-parity.sh`](../../../tests/hot-reload-aot-parity.sh)
  and the real-edit latency check in [`tests/hot-reload-latency.sh`](../../../tests/hot-reload-latency.sh).
  Measure through visible UI application and report watcher, compile/publish, and native apply
  timings separately when diagnosing a slow reload.

## Framework boundaries

- Core must serve arbitrary apps. No product-specific models, labels, storage rules, or workflow
  assumptions in the parser, IR, compiler, backends, DevRuntime, or CLI.
- Shared concepts live in the typed, target-neutral IR and resolve in each backend. Never give one
  primitive independent lookup tables in unrelated generators.
- A native component may implement one reusable platform primitive (a bottom bar), but must not
  invent screen content, titles, or behavior. Tab labels belong to the tab bar; destinations own
  their content.
- Release output is AOT. Resolve names and branches during compilation — no interpreter,
  reflection, or dynamic lookup ships. DevRuntime may interpret IR in debug builds only and must
  track the same typed contract.
- Porting an app feature: decide first whether it is a general capability or app-owned composition.
  Implement capabilities in Nexa; leave product composition in `.nx`.

## Routing map

| Responsibility | File |
|---|---|
| Lexer / parser / AST | `crates/nexa-syntax/src/{lexer,parser,ast}.rs` |
| **Component catalog (grammar source of truth)** | `crates/nexa-syntax/src/catalog.rs` |
| Typed IR, `Type`, `NumericType`, enums | `crates/nexa-ir/src/lib.rs` |
| Shared system icon catalog | `crates/nexa-ir/src/system_icons.rs` |
| IR walk / capability reachability | `crates/nexa-ir/src/{walk,capabilities}.rs` |
| Semantic lowering: components | `crates/nexa-compiler/src/semantic/components.rs` |
| Semantic lowering: expressions, core APIs, types | `crates/nexa-compiler/src/semantic/expressions.rs` |
| Semantic lowering: styles, alignment, effects | `crates/nexa-compiler/src/semantic/styles.rs` |
| Constant folding / dead code | `crates/nexa-compiler/src/optimize.rs` |
| Plugin IDL + manifest parsing | `crates/nexa-plugin-idl/src/{lib,manifest}.rs` |
| Plugin binding generation | `crates/nexa-codegen/src/plugin/` |
| Swift components / lists | `crates/nexa-backend-swift/src/generator/components/` |
| Swift types / structs / expressions | `crates/nexa-backend-swift/src/generator/engine/` |
| Kotlin components / lists | `crates/nexa-backend-kotlin/src/generator/components/` |
| Kotlin types / structs / expressions | `crates/nexa-backend-kotlin/src/generator/engine/` |
| CLI commands and flags | `crates/nexa-cli/src/commands.rs` |
| Project generation, templates | `crates/nexa-cli/src/project.rs`, `src/project/templates.rs` |
| Project config defaults | `crates/nexa-cli/src/config.rs` |
| Generated-doc renderers (CLI-side) | `crates/nexa-cli/src/docs.rs` |
| Build cache and `CACHE_VERSION` | `crates/nexa-cli/src/cache.rs` |
| `nexa plugin` subcommands | `crates/nexa-cli/src/plugin_cli.rs` |
| DevRuntime (iOS / Android) | `runtime/ios/`, `runtime/android/` |
| Shared test support | `crates/nexa-testkit/src/` |

## Testing rules

- Never name a temp directory from a clock. `SystemTime::now().as_nanos()` repeats under
  concurrency and `create_dir_all` is a no-op on an existing path, so two tests silently share a
  tree. Use `nexa_testkit::TempDir::new` / `VacantDir::new`, which claim a name atomically.
- `nexa-testkit` is a `dev-dependency` only and depends on nothing, so any crate can use it without
  inverting the layering.

## Verification

```bash
export CARGO_TARGET_DIR=/tmp/nexa-verification-target   # reuse artifacts; do not delete

cargo check --workspace --all-targets
cargo clippy --workspace --all-targets                 # must be 0 warnings
cargo test --workspace
```

Run the narrowest useful command while iterating (`cargo check -p nexa-compiler`,
`cargo test -p nexa-syntax --test catalog_tests`), then the three full gates once at the end.
After changing anything that creates temporary directories, also run the collision gate:
`cargo test -p nexa-testkit -- --ignored`.
