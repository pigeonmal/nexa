# Nexa Agent Guide (`AGENTS.md`)

Welcome to the Nexa codebase. This document is the single source of truth and mission control for AI agents and human contributors working on Nexa.

---

## 1. What is Nexa?

**Nexa** is an ultra-high-performance Ahead-Of-Time (AOT) transpiler that compiles `.nx` mobile applications directly into native **Swift (SwiftUI)** for iOS and **Kotlin (Jetpack Compose)** for Android.

### Core Objectives:
1. **Uncompromised Performance**: Generate native code that matches or exceeds hand-written Swift and Kotlin. Zero runtime overhead, zero reflection, zero dynamic interpretation.
2. **Minimal Binary Footprint**: No bundled heavyweight runtime engines, JavaScript engines, or embedded interpreters. Applications compile directly against standard platform UI frameworks.
3. **Single Cross-Platform Codebase**: Write modern declarative `.nx` code without having to maintain separate Swift and Kotlin app codebases.
4. **Zero-Cost Native Plugin System**: Strongly-typed native plugin contracts (`.nxid`) supporting direct Swift, Kotlin, and high-performance C++ implementations with zero-copy buffer views and deterministic lifecycle management.

---

## 2. Repository Layout & Crate Architecture

The workspace is structured into specialized, decoupled crates under `crates/`:

```
crates/
├── nexa-syntax/          # Lexer and recursive descent parser; builds AST from .nx source
├── nexa-diagnostics/     # Source spans, compiler errors, and non-fatal warnings
├── nexa-ir/              # Typed, platform-independent Intermediate Representation & IR walker
├── nexa-compiler/        # Semantic analysis, type inference, component validation, and IR optimization
├── nexa-plugin-idl/      # Native plugin contract schema parser and semantic validator (.nxid)
├── nexa-codegen/         # Shared native naming conventions, TargetPlatform, and plugin codegen (Swift, Kotlin, C++)
├── nexa-backend-swift/   # SwiftUI generator (API, components, features, state, views)
├── nexa-backend-kotlin/  # Jetpack Compose generator (API, components, features, state, composables)
├── nexa-lsp/             # Language Server Protocol 3.17 implementation (IDE tooling)
├── nexa-cli/             # Command-line interface (`nexa run`, `build`, `generate`, `audit`, `plugin`)
└── nexa-testkit/         # dev-dependency only: claimed temporary directories for tests
```

`nexa-testkit` depends on nothing and is depended on by nothing at runtime, so it
can sit at the bottom of the graph and be shared by every other crate's tests
without inverting any layering. See [§5.1](#51-temporary-directories-in-tests).

`plugins/` is not part of this repository. It is a git submodule pointing at
[`pigeonmal/nexa-plugins`](https://github.com/pigeonmal/nexa-plugins), which
holds the official plugin packages, one directory per plugin at its root
(`plugins/<name>/`). Plugin work happens in that repository, where
`nexa plugin new`, `check`, and `generate` own the scaffold and validation. Clone
with `--recurse-submodules`, and never commit into the submodule from this
working tree. See [`docs/plugins.md`](file:///docs/plugins.md).

### Dependency Flow:
```mermaid
graph TD
    NX[".nx Source Code"] --> Syntax["nexa-syntax"]
    Syntax --> Compiler["nexa-compiler"]
    Compiler --> IR["nexa-ir"]
    IR --> SwiftBackend["nexa-backend-swift"]
    IR --> KotlinBackend["nexa-backend-kotlin"]
    PluginIDL["nexa-plugin-idl (.nxid)"] --> Codegen["nexa-codegen"]
    Codegen --> SwiftBackend
    Codegen --> KotlinBackend
    SwiftBackend --> CLI["nexa-cli"]
    KotlinBackend --> CLI
    CLI --> NativeApp["Native iOS & Android Builds"]
    Syntax --> LSP["nexa-lsp"]
    Compiler --> LSP
    CLI -. "dev-dependency only" .-> Testkit["nexa-testkit"]
    Compiler -. "dev-dependency only" .-> Testkit
```

### Development hot reload

- `nexa dev` compiles `.nx` files into typed dev modules and sends updates to the platform DevRuntime. The DevRuntime is debug-only; release apps remain AOT-generated SwiftUI and Jetpack Compose.
- Built-in components must use the same per-platform native primitives in AOT output and DevRuntime dispatch. Keep app state identity stable across ordinary module updates.
- Watch source changes with native filesystem notifications and coalesce editor save events for 40 ms. Do not poll or fingerprint the full project tree on every watcher cycle.
- Dev IR revisions are patch sequence tokens; stable state and node identities are carried separately. Do not hash source or plugin trees to create a reload revision.
- Resolve plugin roots at dev startup and reuse them during ordinary hot reloads. Refresh them on a native rebuild. Project config, lockfile, plugin, native asset, and background task changes require a host rebuild because those inputs are compiled into the host or run by the OS.

---

## 3. Strict Coding Standards & Invariants

When contributing to Nexa, agents must adhere strictly to these principles:

1. **Zero Runtime Reflection or Boxing**:
   - Never introduce `AnyMap`, untyped hash maps for parameters, or dynamic string reflection into generated output.
   - All properties, arguments, and return types must be statically typed in the IR.
2. **No `unwrap()` in Production Paths**:
   - Compiler, parser, and code generators must return structured errors (`CompileError`, `Result<T, E>`). Never panic during user compilation.
3. **Avoid Type Erasure in Generated UI**:
   - In Swift: Never use `AnyView` in hot paths or virtualized lists (`NexaFastList`, `NexaFastSectionedList`). Specialize views using generic arguments (e.g. `HeaderContent: View = EmptyView`).
   - In Kotlin: Never box primitive state types. Use `mutableDoubleStateOf`, `mutableIntStateOf`, `mutableLongStateOf` instead of generic `mutableStateOf<Double>`.
4. **Explicit Error Handling**:
   - Nexa uses Rust-style `Result<T, E>` with the `?` postfix propagation operator. Functions and expressions must avoid hidden unchecked exception paths.
5. **Deterministic Scaffolding**:
   - Scaffolding templates in `nexa-cli` and `nexa-codegen` must be strictly deterministic and idempotent.
6. **Customizable components with simple APIs**:
   - Components should expose their meaningful visual and behavioral choices through small, typed, optional named parameters. Omitted parameters keep the platform's native defaults; users should not need to fork a component to customize it.
   - Prefer cohesive parameters over mode flags, duplicate component variants, or verbose workarounds. Keep parameter names and examples easy to read in Nexa.
   - Route every shared parameter through the typed IR, SwiftUI and Compose AOT output, and both DevRuntimes; test defaults and custom values on both platforms.
7. **One canonical Nexa syntax**:
   - Every language feature has one accepted spelling and one canonical form. Do not retain deprecated aliases, optional wrappers, or parallel syntax just for compatibility.
   - App, screen, and component declarations own their state, scope-level lifecycle hooks, and rendered UI nodes directly. Lifecycle hooks use lower camel case (`onAppear`, `onDisappear`, `onFocus`, `onBlur`, `onActive`, `onInactive`, `onBackground`) at their owning declaration's top level.
   - When changing syntax, update the catalog, parser, formatter, editor tooling, tests, examples, and documentation together. Superseded syntax must produce a clear diagnostic that points to the canonical form.

---

## 4. AI Agent Skills & Context Routing

Nexa provides specialized AI agent skills located under `.agents/skills/`. Agents working in this repository should leverage these domain-specific skill guides:

### Available Skills:
1. **[`nexa-app`](file:///.agents/skills/nexa-app/SKILL.md)**:
   - **Role**: Application Architect & Developer
   - **When to Use**: Authoring, refactoring, or troubleshooting mobile applications in `.nx`. Use when the goal is to build cross-platform features without writing manual Swift or Kotlin code.
   - **Key Resources**: `examples/`, [`docs/language-guide.md`](file:///docs/language-guide.md), [`docs/components.md`](file:///docs/components.md).

2. **[`nexa-framework`](file:///.agents/skills/nexa-framework/SKILL.md)**:
   - **Role**: Compiler & Systems Engineer
   - **When to Use**: Modifying the Nexa Rust compiler, AST parser (`nexa-syntax`), typed intermediate representation (`nexa-ir`), CLI (`nexa-cli`), Swift backend (`nexa-backend-swift`), Kotlin backend (`nexa-backend-kotlin`), or language server (`nexa-lsp`).
   - **Key Resources**: `crates/`, [`docs/architecture.md`](file:///docs/architecture.md).

3. **[`nexa-plugin`](file:///.agents/skills/nexa-plugin/SKILL.md)**:
   - **Role**: Native Plugin & Systems Specialist
   - **When to Use**: Designing or implementing strongly-typed native plugins (`.nxid`), platform integrations in Swift / Kotlin, or high-performance C++ native libraries.
   - **Key Resources**: `crates/nexa-plugin-idl/`, `crates/nexa-codegen/`, `examples/plugins/`, [`docs/plugins.md`](file:///docs/plugins.md).

4. **[`nexa-performance`](file:///.agents/skills/nexa-performance/SKILL.md)**:
   - **Role**: Performance & Memory Profiler
   - **When to Use**: Eliminating heap allocations, avoiding view type erasure (`AnyView`), unboxing Kotlin states, profiling virtualized list scrolls, or optimizing zero-copy C++ buffers.
   - **Key Resources**: `crates/nexa-backend-*/`, [`.agents/learnings.md`](file:///.agents/learnings.md), [`docs/architecture.md`](file:///docs/architecture.md).

5. **[`nexa-swift-expert`](file:///.agents/skills/nexa-swift-expert/SKILL.md)**:
   - **Role**: SwiftUI and Swift Concurrency Specialist, sourced from independent upstream experts.
   - **When to Use**: Reviewing or changing generated SwiftUI, Swift 6 concurrency, or Swift plugin code.
   - **Upstream**: Paul Hudson's SwiftUI Pro and Swift Concurrency Pro, pinned in the skill folder.
     Read the Nexa adapter for AOT and parity constraints.
   - **Key Resources**: `.agents/skills/nexa-swift-expert/upstream/`, `crates/nexa-backend-swift/`.

6. **[`nexa-kotlin-expert`](file:///.agents/skills/nexa-kotlin-expert/SKILL.md)**:
   - **Role**: Jetpack Compose and Kotlin Specialist, routed to independent Compose and coroutine experts.
   - **When to Use**: Reviewing or changing generated Compose UI, Kotlin lifecycle/coroutines, or
     Kotlin plugin code.
   - **Upstream**: Compose Agent by Ivan Morgillo and AlDefy's Compose Expert, pinned in the skill
     folder. Read the Nexa adapter for AOT and parity constraints.
   - **Key Resources**: `.agents/skills/nexa-kotlin-expert/upstream/`, `crates/nexa-backend-kotlin/`.

7. **[`nexa-ui-parity`](file:///.agents/skills/nexa-ui-parity/SKILL.md)**:
   - **Role**: Cross-platform UI Parity Specialist
   - **When to Use**: Investigating or fixing visual or interaction mismatches across iOS and Android, or between AOT and DevRuntime.
   - **Key Resources**: `examples/component-parity/`, `PARITY.md`, `tests/fixtures/component-parity-status.json`.

### Routing Matrix:

| Task Type | Relevant Skill | Primary Code / Docs Location |
|---|---|---|
| **Authoring `.nx` Apps** | [`nexa-app`](file:///.agents/skills/nexa-app/SKILL.md) | `examples/`, [`docs/language-guide.md`](file:///docs/language-guide.md) |
| **Compiler, AST, IR, or Backends** | [`nexa-framework`](file:///.agents/skills/nexa-framework/SKILL.md) | `crates/nexa-compiler/`, `crates/nexa-ir/`, [`docs/architecture.md`](file:///docs/architecture.md) |
| **SwiftUI / Swift Concurrency output** | [`nexa-swift-expert`](file:///.agents/skills/nexa-swift-expert/SKILL.md) | `crates/nexa-backend-swift/`, `.agents/skills/nexa-swift-expert/upstream/` |
| **Jetpack Compose / Kotlin output** | [`nexa-kotlin-expert`](file:///.agents/skills/nexa-kotlin-expert/SKILL.md) | `crates/nexa-backend-kotlin/`, `.agents/skills/nexa-kotlin-expert/upstream/` |
| **Native Plugins (Swift, Kotlin, C++)** | [`nexa-plugin`](file:///.agents/skills/nexa-plugin/SKILL.md) | `crates/nexa-plugin-idl/`, `crates/nexa-codegen/`, [`docs/plugins.md`](file:///docs/plugins.md) |
| **Performance Profiling & Optimization** | [`nexa-performance`](file:///.agents/skills/nexa-performance/SKILL.md) | `crates/nexa-backend-*/`, [`.agents/learnings.md`](file:///.agents/learnings.md) |
| **Cross-platform UI parity mismatches** | [`nexa-ui-parity`](file:///.agents/skills/nexa-ui-parity/SKILL.md) | `examples/component-parity/`, `PARITY.md`, `crates/nexa-backend-swift/`, `crates/nexa-backend-kotlin/`, `runtime/` |

---

## 5. Verification Commands

Before concluding any change, agents must run and verify:

```bash
# Keep all verification commands on the same persistent target directory so
# Cargo can reuse artifacts across check, clippy, and test. This workspace's
# default target directory can be very large and slow to scan in this setup.
export CARGO_TARGET_DIR=/tmp/nexa-verification-target

# 1. Type checking across all workspace crates and targets
cargo check --workspace --all-targets

# 2. Strict linter verification
cargo clippy --workspace --all-targets

# 3. Complete test suite execution
cargo test --workspace
```

During implementation, run the narrowest useful command first, for example
`cargo check -p nexa-compiler` or
`cargo test -p nexa-compiler --test core_fast_list_move`. Run the three full
workspace gates once at the end of a change, not after every edit. Keep Cargo's
incremental compilation enabled and reuse the same `CARGO_TARGET_DIR` between
commands. Do not delete `target/` or the shared verification target to speed up
builds; removing them discards the compiled dependencies and makes the next
verification a cold build.

### 5.1 Generated Documentation

Any Markdown table that restates a machine-readable source of truth must be
generated and gated, not maintained by hand. The workspace already proved the
pattern with the parser catalog (`docs/syntax-audit.md`, the TextMate grammar);
these sources are gated the same way:

| Published table | Source of truth | Gate |
|---|---|---|
| `docs/syntax-audit.md` (whole file) | `nexa_syntax::catalog` | `cargo test -p nexa-syntax` |
| `docs/system-icons.md#3-catalog-of-shared-icons` | `nexa_ir::system_icons::SHARED_ICONS` | `cargo test -p nexa-ir --test system_icon_docs` |
| `README.md#official-native-plugins`, `docs/plugins.md` (3 tables) | `plugins/*/plugin.config.nx` | `cargo test -p nexa-cli --test plugin_reference` |
| `docs/getting-started.md#configuration-options-reference` | `ProjectConfig::from_defaults` | `cargo test -p nexa-cli --test project_config_reference` |
| `docs/getting-started.md#cli-command-matrix` | the CLI's command and flag tables | same |
| `docs/language-guide.md#primitive-scalar-types` | `swift_type` / `kotlin_type` in both backends | `cargo test -p nexa-cli --test language_reference` |
| `docs/architecture-audit.md` newest row | `cache::CACHE_VERSION` | `cargo test -p nexa-cli --test cache_audit` |

Rules for adding one:

- Put a `render_*` function next to the data it renders, in the crate that owns
  the data. Do not teach `nexa-cli` about the parser catalog, and do not teach
  `nexa-ir` about the CLI.
- Mark the generated span with `<!-- nexadoc:begin NAME -->` /
  `<!-- nexadoc:end NAME -->`. Surrounding prose stays hand-written and
  editable. Use `nexa_testkit::assert_region` for a partial document and
  `nexa_testkit::assert_snapshot` for a wholly generated one.
- Regenerate with `NEXA_UPDATE_SNAPSHOTS=1` and commit the result. The gate
  fails without it and names the line that differs.
- `nexa_testkit::docs` serializes these gates process-wide, so several regions
  of one file cannot clobber each other under `cargo test`'s parallelism.
- Never generate *prose*. An editorial column (a plugin's one-line summary, a
  field's description) lives in a `&'static` table in the owning crate, and a
  test fails when a real package or key has no entry — so a new item cannot go
  undocumented, but the wording still lives with the code it describes.
- `plugins/` is a submodule. Plugin-manifest gates skip cleanly when it is
  absent rather than failing a contributor who cloned without `--recurse-submodules`.

### 5.2 Temporary Directories in Tests

Tests must never name a temporary directory from a clock reading.
`SystemTime::now().as_nanos()` repeats under concurrency — the clock is far
coarser than a nanosecond — and `create_dir_all` on an existing directory is a
no-op rather than an error, so two tests silently share one tree and whichever
finishes first deletes the other's files. That surfaces as `NotFound` on a write
whose `create_dir_all` succeeded moments earlier, and only under load.

Use `nexa_testkit` instead, which claims a name through `create_dir` and retries
on collision:

```rust
// A directory, removed even if an assertion panics.
let scratch: nexa_testkit::TempDir = nexa_testkit::TempDir::new("nexa-my-test");

// A claimed name whose directory does not exist yet, for `nexa create` and
// other consumers that refuse an existing directory. Still a guard, so
// whatever the consumer scaffolds is removed on drop.
let vacant: nexa_testkit::VacantDir = nexa_testkit::VacantDir::new("nexa-my-test");
```

`nexa-testkit` is a `dev-dependency` only and never reaches a shipped binary, so
`nexa-cli` and `nexa-compiler` can both use it without inverting the layering
between real crates. Production code that needs the same guarantee cannot use a
dev-dependency; `src/audit/native.rs` shows the inline form.

Run the collision gate after changing anything that creates temporary
directories. It is `#[ignore]`d so the default suite stays fast:

```bash
# 4. Temporary-directory collision gate (heavy; 36,000 concurrent claims)
cargo test -p nexa-testkit -- --ignored
```

---

## 6. Living Documentation Standards & Visual Excellence

All documentation files (`.md`) across `nexa` and `nexa-plugins` must adhere to these non-negotiable standards. Documentation is treated with the same engineering rigor as production code.

### Core Invariants:
1. **Zero Unformatted Walls of Text (Scannability First)**:
   - Dense prose paragraphs longer than 3–4 lines are strictly prohibited.
   - Information must be structured into scannable markdown tables, parameter matrices, visual hierarchy diagrams (Mermaid), bullet points, and GitHub-style callouts (`> [!NOTE]`, `> [!TIP]`, `> [!IMPORTANT]`, `> [!WARNING]`).
   - Every document must open with a quick visual badge/metadata row, a concise 1–2 sentence executive summary, and a copy-pasteable 10-second Quick Start snippet.
2. **100% Comprehensive API Surface Coverage**:
   - Every document covering an API, component, plugin, or syntax feature must document **100%** of its public surface. Never omit options or resort to "etc.".
   - **Components**: Exhaustive parameter tables including exact types, default values, nullability, and behavioral notes, plus all supported child blocks and chained dot-modifiers.
   - **Plugins (`.nxid`)**: Every struct, enum, error variant, property, synchronous method, asynchronous method, and native event callback must be tabulated with complete signatures.
   - **Language syntax**: All keywords, primitive and compound types, operators, and collection member methods must be defined with exact typing rules.
3. **Production-Grade, Realistic Code Examples**:
   - Trivial placeholder examples (`foo()`, `bar()`, `1 + 1`, meaningless labels) are forbidden.
   - Code samples must represent real-world mobile app scenarios: authenticated profile views, interactive task lists with timestamps and priority badges, shopping cart totals, reactive SQL queries with loading and empty states, media player controls, gesture handlers, and background tasks.
4. **Strict Syntax Currency (Zero Deprecated Patterns)**:
   - All code snippets must match the active compiler grammar (`crates/nexa-syntax/src/catalog.rs`) and pass compilation.
   - Outdated and removed concepts (such as legacy `@query` annotations, untyped property dictionaries, or deprecated lifecycle hooks) must never appear. Use modern reactive primitives (`Signal<T>`, `observeQuery`) and declared state (`state name: Type = init`).
5. **Architectural Transparency**:
   - Technical explanations must detail native platform mapping (SwiftUI on iOS vs. Jetpack Compose on Android), threading models, memory ownership, and performance implications (e.g. avoiding type erasure `AnyView` or primitive boxing).
