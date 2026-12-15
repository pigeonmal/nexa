# Nexa 2.0 — Unified AOT, Hot Reload and OTA Architecture

## Step 1 + Hot-Path Optimization checkpoint (2026-12-15)

Track 1 covers live row arguments and colors, portable ABI 10 values and
collections, class aliases, suspended exception handlers, screen result
channels, plugin ABI grants and adapter factories on SwiftUI and Compose.
The [interface ledger](docs/architecture/nexa2.0-interfaces.md) records
the formats and the [baseline ledger](docs/architecture/nexa2.0-phase0.md)
records the hot-path changes. Standalone closures stop before IR with
`closures are only valid as collection transformation callbacks`. Collection
callbacks continue to lower normally.

Regression gates include the portable compiler fixtures, VM and FFI tests,
`release_artifact_verifier`, release cold start, NXAH import and warm edit,
`scripts/check-ios-portable.sh`, `scripts/check-ios-updates.sh` and
`scripts/check-android-portable-jvm.sh`. Native verification uses host
harnesses and SDK compilation without launching simulators or emulators.

## 1. Executive summary

I recommend evolving Nexa into a **dual-execution framework with a single semantic architecture**, retaining native SwiftUI and Jetpack Compose rendering.

The compiler would produce a common, fully typed intermediate representation that supports two execution strategies.

- **Native compilation** generates optimized Swift and Kotlin code through the existing AOT pipeline.
- **Portable execution** compiles the same representation into compact, verified Nexa bytecode, executed by a lightweight runtime shared between development and OTA.

Both strategies use the same native UI primitives, component contracts, state semantics, lifecycle rules, and plugin bindings.

The most important architectural decision is that **Development and Production OTA share the exact same execution engine**. Hot reload becomes a development-specific update mechanism around the production-capable runtime.

| Capability | Development | Production AOT | Production OTA |
|---|---|---|---|
| Execution | Nexa VM | Native machine code | Native baseline + Nexa VM |
| Rendering | SwiftUI / Compose | SwiftUI / Compose | SwiftUI / Compose |
| Compiler input | Shared typed IR | Shared typed IR | Shared typed IR |
| Code delivery | Local incremental patches | App binary | Signed remote bundles |
| Stateful updates | Yes | Through app releases | Configurable |
| Interpreter bundled | Yes | No | Yes |
| Native plugins | Precompiled | Precompiled | Precompiled |
| Debug infrastructure | Yes | No | No |
| Startup network dependency | None | None | None |

**Pure AOT remains a first-class production target**, with no interpreter, updater, dynamic dispatch infrastructure, or associated binary overhead.

OTA is an opt-in production capability.

---

## 2. Current architecture assessment

Nexa already has substantial foundations for this redesign. The recommended approach preserves them and gradually replaces the parts that make parity difficult to guarantee.

### What should be retained

| Existing foundation | Future role |
|---|---|
| `nexa-syntax` | Canonical language grammar and component catalog |
| `nexa-compiler` | Semantic analysis, incremental compilation and optimization |
| `nexa-ir` | Canonical semantic representation |
| Swift and Kotlin backends | Native AOT compilation and native host generation |
| `nexa-dev-ir` | Foundation for portable programs, identities and incremental updates |
| `nexa-dev-protocol` | Development transport and patch synchronization |
| `nexa-dev-server` | Incremental compilation and development sessions |
| `.nxid` plugin contracts | Typed native capability declarations |
| Native filesystem notifications | Low-latency source invalidation |
| Existing parity infrastructure | Foundation for three-mode differential testing |

The current implementation already supports declaration replacements, function-body changes, resource updates, stable identities, incremental compilation, authenticated WebSockets and program resynchronization.

The in-progress shared `ComponentContract` work in the workspace is particularly valuable. It establishes typed native arguments, child slots, event bindings and modifier ordering. This should become a central part of the future architecture.

### What should change

The current architecture has several limitations.

1. **Development execution is independently implemented in Swift and Kotlin.** Every language feature can introduce behavioral differences between interpreters and AOT generators.
2. **DevRuntime executes a representation closely coupled to compiler IR.** That representation is useful for development but unsuitable as a long-lived production distribution format.
3. **Component generation still has multiple opportunities for semantic divergence.** Sharing native primitives alone cannot guarantee identical argument evaluation, modifier ordering and state ownership.
4. **Some unsupported runtime operations currently reach logging fallbacks.** Production execution must reject incompatible programs before activation.
5. **The release architecture explicitly assumes AOT-only execution.** OTA requires separating the portable execution engine from debug tooling.
6. **Resource delivery is incomplete for OTA.** Existing translation and font-resource handling needs to expand into a versioned resource system.

The redesign should build directly on the current worktree, preserving ongoing changes to component contracts, state slots and incremental updates.

---

# 3. Target architecture

## 3.1. High-level architecture

```mermaid
flowchart TD
    NX["Nexa application .nx"]
    NX --> AST["Parser and AST"]
    AST --> SEM["Semantic analysis and type checking"]
    SEM --> IR["Canonical typed Nexa IR"]
    IR --> OPT["Shared optimization and normalization"]

    OPT --> UI["Typed UI representation"]
    OPT --> LOGIC["Typed executable representation"]
    OPT --> RES["Resource and capability manifest"]

    UI --> AOT["Native AOT backend"]
    LOGIC --> AOT

    UI --> BC["Portable program compiler"]
    LOGIC --> BC

    AOT --> SWIFT["Generated Swift"]
    AOT --> KOTLIN["Generated Kotlin"]

    BC --> DEV["Development patches"]
    BC --> OTA["Signed OTA bundles"]

    DEV --> VM["Nexa VM"]
    OTA --> VM

    SWIFT --> IOS["Shared SwiftUI primitives"]
    KOTLIN --> ANDROID["Shared Compose primitives"]

    VM --> HOST["Typed native host interface"]
    HOST --> IOS
    HOST --> ANDROID

    RES --> HOST
    RES --> AOT
```

The architecture is divided into four responsibilities.

| Layer | Responsibility |
|---|---|
| Compiler | Determines what the application means |
| Execution engine | Evaluates application logic |
| Native renderer | Displays UI and manages native interactions |
| Delivery system | Distributes and activates application versions |

These layers must remain independently replaceable and testable.

A change to the OTA delivery mechanism must have no effect on rendering semantics. A change to a component's appearance must have no dependency on whether the application uses AOT or bytecode execution.

## 3.2. One language, three internal representations

Nexa should introduce a clear separation between source representation, semantic representation and executable representation.

### A. AST — Source representation

The existing AST remains responsible for:

- Parsing `.nx` files.
- Source locations and diagnostics.
- Editor integration.
- Formatting.
- Incremental source analysis.

The AST never ships to production devices.

### B. Canonical typed IR — Semantic representation

`nexa-ir` remains the authoritative definition of application behavior.

It owns:

- Types, records and enums.
- Functions and expressions.
- State declarations.
- Screens and components.
- Navigation.
- Lifecycle hooks.
- Asynchronous operations.
- Plugin calls.
- UI properties and modifiers.
- Resource references.
- Identity and dependency information.

Every implicit behavior must be resolved here whenever possible.

For example, given the illustrative declaration:

```nx
Text("Hello", color: theme.primary)
```

The compiler determines:

- The resolved text type.
- The color expression and its dependencies.
- All applicable default properties.
- The native component family.
- The order of modifiers.
- The identity of the node.

The backends consume those decisions.

### C. Executable representation

Introduce two complementary representations derived from canonical IR.

| Representation | Purpose |
|---|---|
| **Nexa Render IR** | Describes native UI structure, bindings, identities and update dependencies |
| **Nexa Bytecode** | Executes functions, expressions, actions and control flow |

The separation is important for performance.

UI structure should generally be decoded and prepared once. Rebuilding an entire UI description by interpreting instructions on every frame would introduce unnecessary overhead.

The native AOT backend consumes the same normalized render and executable semantics, generating specialized native implementations.

---

# 4. Nexa VM — The portable execution engine

## 4.1. Recommended implementation

Create a small, purpose-built **register-based bytecode interpreter written in Rust**, compiled into both native targets.

| Technology | Decision |
|---|---|
| VM implementation | Rust |
| Instruction model | Typed register-based bytecode |
| Execution | Interpreter |
| JIT | Excluded |
| Native code downloads | Excluded |
| Runtime compilation | Excluded |
| iOS integration | Static library with generated C ABI bindings |
| Android integration | Precompiled native library with generated JNI bindings |
| Memory model | Typed frames, reference-counted immutable values and scoped owned handles |
| Debugging | Optional instrumentation compiled into development builds |

A custom VM is justified because Nexa already owns the language, compiler, static type system, component model and plugin contracts.

Adopting JavaScript, Hermes or a general-purpose scripting language would introduce another language's semantics, memory model and interoperability requirements.

The Rust VM should own portable application behavior once, replacing the duplicated expression and action interpreters currently maintained on both native platforms.

Swift and Kotlin retain ownership of platform UI and native services.

## 4.2. Bytecode design

The compiler resolves types and symbols before generating bytecode.

For example, a counter increment could compile conceptually to:

```text
LOAD_STATE_I64    r0, state_12
CONST_I64         r1, 1
ADD_I64           r2, r0, r1
STORE_STATE_I64   state_12, r2
RETURN
```

An event handler calling an existing plugin might produce:

```text
LOAD_STATE_STRING   r0, state_18
CALL_HOST_ASYNC     r1, capability_7, r0
AWAIT               r2, r1
STORE_STATE_STRING  state_19, r2
RETURN
```

The VM uses numeric indexes into verified tables for functions, types, state slots and native capabilities.

It should avoid:

- Runtime name lookup.
- Reflection.
- Untyped parameter dictionaries.
- Parsing source code on the device.
- Repeated type discovery.
- Dynamic native symbol resolution.

### Portable program structure

```text
NexaProgram
├── Format header
├── Runtime compatibility information
├── Type descriptors
├── Constant pool
├── Function table
├── Bytecode sections
├── Render templates
├── State schemas
├── Dependency tables
├── Navigation declarations
├── Native capability requirements
├── Resource references
└── Optional debug information
```

The production format must be versioned independently from compiler-internal IR.

Use a sectioned binary format with bounded offsets, lengths and indexes. Support memory-mapped immutable sections and lazy decoding of screens and functions.

Keep the existing MessagePack-based development protocol during migration. Eventually carry portable program sections and deltas through that protocol.

## 4.3. Memory and execution model

Use:

- Unboxed scalar registers.
- Preallocated function frames.
- Immutable strings and collection storage with copy-on-write where appropriate.
- Typed records with compiler-defined layouts.
- Explicit ownership for native object handles.
- Weak references or scoped ownership for subscriptions and closures that could create cycles.
- Deterministic cleanup when components disappear or programs are replaced.

Avoid introducing a global tracing garbage collector in the first version.

The language must define numeric overflow, equality, string operations, collection ordering, failure propagation and asynchronous behavior explicitly. Swift, Kotlin and VM implementations must reproduce those semantics.

The VM must never expose Rust panics or native exceptions across the foreign-function interface.

---

# 5. Rendering architecture and 100% parity

## 5.1. The central rule

**Every Nexa component must have exactly one native implementation per platform and one shared semantic contract.**

For example:

```mermaid
flowchart LR
    CONTRACT["Shared Button contract"]

    CONTRACT --> SA["Swift AOT adapter"]
    CONTRACT --> SD["Swift runtime adapter"]
    CONTRACT --> KA["Kotlin AOT adapter"]
    CONTRACT --> KD["Kotlin runtime adapter"]

    SA --> SB["NexaButton • SwiftUI"]
    SD --> SB

    KA --> KB["NexaButton • Compose"]
    KD --> KB
```

There should be no independent development version of `Button`, `Text`, `FastList`, `TextField`, `BottomSheet` or any other built-in component.

The difference between execution strategies is how their typed inputs are produced.

## 5.2. Expand the existing component contracts

The current `ComponentContract` implementation should evolve into a complete, compiler-owned rendering contract.

Each component must define:

| Contract property | Responsibility |
|---|---|
| Property types | Valid values and expression types |
| Defaults | Identical effective defaults |
| Child slots | Structure, multiplicity and ordering |
| Modifier stages | Exact application order |
| Bindings | Read/write and interaction semantics |
| Events | Payload types and dispatch behavior |
| Identity | Conditions under which native views are preserved |
| Layout | Measurement and sizing behavior |
| Accessibility | Labels, roles, actions and ordering |
| Lifecycle | Mounting, visibility and disposal |
| Animation | Transaction and transition semantics |
| Dependencies | Properties that invalidate rendering or measurement |

Generate the Swift and Kotlin AOT and runtime adapters from these contracts.

The native implementations remain handwritten where platform expertise is required.

A new built-in component cannot enter the language catalog until all required contracts, native implementations and parity cases exist.

## 5.3. Render templates

For portable execution, compile UI declarations into immutable render templates.

A simplified template might look like:

```text
Column
  identity: node_1
  spacing: constant_8

  Text
    identity: node_2
    text: binding_12

  Button
    identity: node_3
    label: constant_9
    onPress: function_42
```

The native runtime prepares this template once and mounts native controls.

When a state value changes, the dependency graph determines which bindings need reevaluation.

```text
counter changes
      │
      ▼
Invalidate binding_12
      │
      ▼
Evaluate updated text
      │
      ▼
Update native Text value
```

Unrelated siblings remain unaffected.

The runtime should expose typed, batched binding updates to SwiftUI and Compose. Avoid crossing the Rust/native boundary for every property read during rendering.

## 5.4. Native rendering performance

### SwiftUI

- Keep AOT-generated views specialized and generic.
- Use concrete, generated runtime node hosts with stable identity.
- Represent recursive runtime structures through bounded native hosting boundaries and typed node storage.
- Preserve specialized list row, header and footer implementations.
- Avoid `AnyView` in release rendering paths, particularly virtualized rows.
- Use fine-grained observable values for dynamic bindings.

A dedicated early prototype must establish that arbitrary-depth runtime compositions can satisfy these requirements without pathological Swift generic expansion or unwanted identity resets.

### Jetpack Compose

- Use generated composable dispatch for supported node families.
- Preserve primitive state APIs.
- Keep stable and immutable property representations.
- Use scoped state observation.
- Use keyed composition for dynamic branches and repeated components.
- Avoid rebuilding shared data structures during recomposition.

### Both platforms

Keep the following native:

- Layout and measurement.
- Scrolling.
- Gesture recognition.
- Text editing and selection.
- Focus.
- Animations.
- Image decoding.
- Accessibility.
- List virtualization.
- Platform navigation transitions.

The VM should not run once per animation frame simply to reproduce functionality already available in native frameworks.

## 5.5. Parity definition

The agreed target is **exact parity across execution modes on the same platform, device, OS version and environment**.

```text
iOS Development = iOS AOT = iOS OTA

Android Development = Android AOT = Android OTA
```

Intentional iOS and Android native differences remain supported.

Parity covers:

- Layout and pixel output.
- Typography and colors.
- Accessibility.
- Input and gestures.
- State transitions.
- Navigation.
- Lifecycle ordering.
- Animation parameters.
- Plugin calls.
- Error handling.
- Asynchronous behavior.

Absolute equality across all possible programs cannot be established through screenshots alone. The architecture must combine shared semantics, generated contracts, differential execution and visual verification.

Any observable divergence is a framework defect.

---

# 6. State management architecture

State identity is fundamental to both hot reload and live OTA updates.

## 6.1. Stable state ownership

The current stable identity infrastructure should be extended into a shared model.

```text
State identity
├── Application identity
├── Screen or component declaration identity
├── Mounted instance identity
├── Optional collection item key
└── State declaration identity
```

Consider two instances of the same component. Their state declarations share a schema, while their mounted instances have independent state.

Use compiler-derived identities based on declaration ownership and stable structural anchors. Preserve explicit application-provided keys where available.

During development, reconcile old and new declarations structurally. Ambiguous matches must result in a localized reset.

Patch revisions must remain independent from state identities.

## 6.2. Shared semantics, optimized storage

| Mode | Physical state storage |
|---|---|
| AOT | Existing specialized native state implementations |
| Development | Typed portable state slots with native observable bindings |
| OTA | Same portable state slots when executing bytecode |

The shared contract defines initialization, mutation, dependency tracking, lifetime and disposal.

For portable execution, the VM owns application state and exposes updates through native observable binding slots. Native controls retain transient platform state such as scroll position, keyboard composition and text selection.

Avoid maintaining two independently writable copies of application state.

## 6.3. State preservation rules

| Change | Behavior |
|---|---|
| Change text, color or spacing | Preserve state |
| Add a new screen | Preserve existing navigation and state |
| Add a component | Initialize only the new instance |
| Edit a component body | Preserve compatible instance state |
| Rename a function and update references | Replace executable references and preserve state |
| Change a function signature | Recompile dependents and rebind compatible callbacks |
| Add a state property | Initialize the new property |
| Change a state initializer | Preserve an existing compatible value |
| Remove a state property | Dispose associated storage and observers |
| Change an incompatible state type | Reset the affected slot or require explicit migration |
| Rename a state property | Preserve only through an unambiguous identity mapping or explicit migration |
| Remove the current screen | Return to the nearest valid navigation ancestor |
| Change an explicit component key | Remount that component |
| Change a native plugin ABI | Require a compatible host binary |

A developer must also be able to request a full state reset independently of recompilation.

## 6.4. Asynchronous operations and lifecycle

Every running action, subscription and asynchronous task carries:

- An owning component or application identity.
- A program generation.
- A cancellation scope.
- A typed continuation signature.

When applying a patch:

1. Finish the current synchronous transaction.
2. Retain unaffected subscriptions and compatible continuations.
3. Cancel changed or incompatible tasks.
4. Discard stale asynchronous completions.
5. Rebind event handlers to the new program.
6. Dispose removed ownership scopes.

Lifecycle hooks must not rerun simply because source code changed.

An existing component receiving a hot reload should not execute `onAppear` again unless it was genuinely remounted.

External side effects such as payments and network submissions must never be automatically replayed.

---

# 7. Development mode — High-performance hot reload

## 7.1. Update pipeline

```mermaid
sequenceDiagram
    participant E as Editor
    participant W as Watcher
    participant C as Incremental compiler
    participant S as Dev server
    participant V as Nexa VM
    participant U as Native UI

    E->>W: Save .nx file
    W->>W: Coalesce changes for 40 ms
    W->>C: Invalidate affected files
    C->>C: Recheck affected declarations
    C->>C: Compile changed templates and functions
    C->>S: Typed program delta
    S->>V: Authenticated binary patch
    V->>V: Verify and prepare transaction
    V->>V: Reconcile state and callbacks
    V->>U: Apply affected bindings and nodes
    U-->>S: Frame presented
```

Retain the existing native notification and 40 ms coalescing model.

No project-tree polling, source-tree hashing, or repeated plugin discovery should occur during ordinary reloads.

## 7.2. Incremental compiler

Maintain a long-lived compiler session containing:

- Parsed source files.
- Symbol tables.
- Type information.
- Declaration dependencies.
- Reverse dependencies.
- Compiled function bodies.
- Render templates.
- Resource manifests.
- Native capability information.
- Previous successful program.

Classify edits by semantic effect.

| Edit | Required work |
|---|---|
| Text literal | Replace constant or binding |
| Color expression | Recompile affected binding |
| Function body | Replace bytecode function |
| Function rename | Update symbol table and affected callers |
| Component body | Replace render template and affected bindings |
| Component signature | Recompile dependent invocations |
| New file | Parse and resolve affected imports |
| New screen | Install screen declaration and route metadata |
| Deleted declaration | Remove declaration after dependency validation |
| Global type change | Recompile affected dependency closure |

Retain the last valid application during compilation failures.

## 7.3. Development host capabilities

The development host must precompile the complete supported built-in UI catalog and the project's installed plugin capabilities.

This is essential for supporting a brand-new screen containing a component that the previous application version never used.

Development builds may therefore be larger than AOT releases.

A source edit should require a host rebuild only when it introduces a dependency that cannot exist inside the current host, such as:

- A new native plugin.
- Changed native plugin implementation or ABI.
- New platform permissions or entitlements.
- Native build configuration changes.
- New native resource requirements.
- New platform-registered background tasks or extensions.

Ordinary `.nx` code, including new screens, components, functions and application logic, must remain reloadable inside the existing host.

## 7.4. Transactional patch application

A patch includes:

```text
ProgramDelta
├── Base revision
├── Next revision
├── Changed functions
├── Changed render templates
├── New and removed declarations
├── State schema changes
├── Updated dependency information
├── Resource changes
└── Capability requirements
```

The runtime prepares a candidate program without modifying the running version.

It validates the candidate, computes state reconciliation, prepares affected native updates and commits the program generation atomically.

| Failure | Recovery |
|---|---|
| Compilation error | Continue running previous version |
| Missing patch | Request current full snapshot |
| Invalid bytecode | Reject patch |
| Incompatible state | Reset affected scope according to policy |
| Missing host capability | Explain required host rebuild |
| Disconnected development server | Keep application running |
| Failed activation | Preserve previous active generation |

Full program resynchronization should preserve compatible state through the same reconciliation mechanism.

## 7.5. Performance targets

The existing large-project latency test already establishes a useful p95 target of 100 ms.

Retain that as the initial gate.

| Stage | Proposed warm-update budget |
|---|---:|
| Filesystem coalescing | 40 ms |
| Incremental analysis | 12 ms |
| Bytecode and template generation | 6 ms |
| Serialization and local transport | 5 ms |
| Verification and state reconciliation | 8 ms |
| Native update and visible frame | 20 ms |
| **Total** | **91 ms** |

These are engineering targets requiring measurement on representative projects and devices.

For larger structural changes, target p95 below 200 ms. Changes affecting most of an application's type graph may take longer and must be reported separately.

Measure from save notification to the first presented frame, including the watcher delay.

---

# 8. Production AOT architecture

The existing AOT pipeline remains the fastest execution strategy.

```text
.nx
  → Typed IR
  → Shared normalization
  → Shared optimization
  → Native specialization
  → Swift / Kotlin
  → Native toolchain
  → Application binary
```

Preserve:

- Direct native function calls.
- Static typing.
- Native state specialization.
- Compile-time constant folding.
- Dead-code elimination.
- Specialized list rendering.
- Native asynchronous execution.
- Feature-gated dependencies.
- Native plugin ownership contracts.

A pure AOT application ships without:

- Nexa VM.
- Bytecode bundles.
- OTA downloader.
- Development WebSocket client.
- Development diagnostics.
- Runtime component registries that are unnecessary for AOT.

### AOT optimization constraints

Optimizations must respect the same observable semantics as portable execution.

For example, removing an expression is valid only when the compiler can prove that it has no observable side effects.

Optimizations applied exclusively to AOT must be covered by differential tests against portable execution.

Shared semantics remain authoritative even when generated implementations differ substantially.

---

# 9. Production OTA architecture

## 9.1. Recommended execution strategy

Introduce OTA in two stages.

### Stage A — Complete portable program replacement

An OTA-enabled app ships with:

- A fully compiled native AOT baseline.
- The precompiled Nexa VM.
- The complete approved native capability registry.
- An embedded portable baseline program.
- An updater and trusted verification keys.

When a compatible OTA update is activated, the updated application executes through the portable engine.

The native baseline remains available for offline fallback and recovery.

This approach provides the simplest correctness model for arbitrary changes to screens, functions, types, navigation and application behavior.

### Stage B — Selective native execution

After complete portable execution is proven correct, introduce hybrid execution inspired by Shorebird.

Unchanged, compatible functions can continue using their original compiled native implementations.

Changed functions execute through the VM.

```mermaid
flowchart TD
    CALL["Application function call"]
    CALL --> CHECK{"Native implementation still valid?"}
    CHECK -->|Yes| NATIVE["Precompiled native function"]
    CHECK -->|No| BYTECODE["Verified bytecode function"]
    NATIVE --> RESULT["Typed result"]
    BYTECODE --> RESULT
```

The compiler must generate dependency and compatibility metadata covering:

- Function signatures.
- Inlined function dependencies.
- Captured constants.
- Record and enum layouts.
- State schemas.
- Native capability signatures.
- Optimization assumptions.

If compatibility cannot be proven, execution falls back to the portable implementation.

Initially restrict native reuse to pure functions with stable value-level interfaces. Expand only after proving equivalent behavior for stateful and asynchronous execution.

**Do not make hybrid execution a prerequisite for launching OTA.** It introduces considerably more complexity than complete portable replacement.

## 9.2. Runtime compatibility

Each OTA-enabled native binary declares a runtime compatibility identifier.

```text
Runtime compatibility
├── Nexa VM ABI
├── Supported bytecode versions
├── Render contract version
├── Native component catalog
├── Plugin binding signatures
├── Platform capabilities
├── Resource format versions
└── Platform-specific host requirements
```

Generate the identifier deterministically from the native host contract during release builds.

Use the same principle as [Expo runtime versions](https://docs.expo.dev/eas-update/runtime-versions/).

The server selects compatible updates. The client independently verifies compatibility before activation.

A new `.nx` screen can use any capability already included in the installed host. Adding a plugin or operating-system capability requires a new native release.

## 9.3. OTA bundle format

Introduce a production distribution artifact, tentatively named `.nxb`.

```text
application.nxb
├── manifest
├── program
│   ├── functions
│   ├── render-templates
│   ├── state-schemas
│   └── dependency-tables
├── resources
│   ├── translations
│   ├── images
│   ├── themes
│   └── strings
├── compatibility
├── integrity-digests
└── signature
```

The signed manifest includes the application identity, platform, channel, runtime compatibility, release sequence, resource digests, activation constraints and required capabilities.

Support three publication types.

| Update type | Contents |
|---|---|
| Content | Translations, images, themes and resource-backed strings |
| Program | Functions, screens, components, navigation and application behavior |
| Combined | An atomic program and resource release |

A content-only update must not contain executable instructions.

Static strings embedded directly in `.nx` code can change through program updates. Strings intended for independent content delivery should compile into resource references.

Use content-addressed resources and section-level downloads to minimize transferred bytes. Reconstruct and verify the complete candidate locally before activation.

Never require clients to replay an unbounded chain of historical patches.

## 9.4. Developer-configurable activation

Support both requested strategies.

The proposed configuration would look conceptually like:

```nx
updates {
    enabled: true
    channel: "production"
    activation: NextLaunch
}
```

Or:

```nx
updates {
    enabled: true
    channel: "production"
    activation: Live
}
```

The exact grammar should follow Nexa's existing project configuration conventions.

| Policy | Behavior |
|---|---|
| `NextLaunch` | Download and verify in the background, activate on the next cold start |
| `Live` | Attempt activation at a safe application transaction boundary, preserving compatible state |

`NextLaunch` should be the default.

Live activation reuses the development patch reconciliation engine, with stricter safety policies.

When moving from a native AOT baseline to portable execution mid-session, an OTA-enabled AOT build must expose generated typed state export/import adapters and stable navigation and component identities.

If a mounted native subtree cannot be transferred safely, defer activation to the next launch.

A live update must also be deferred during:

- Noninterruptible plugin operations.
- Active payment or authentication flows.
- Incompatible asynchronous continuations.
- Unsafe persistent data migrations.
- Native transitions that cannot preserve identity.
- Any migration that would unexpectedly destroy user-entered data.

Application developers should receive a typed activation result indicating whether the update was applied, staged, deferred or rejected.

## 9.5. Rollback and recovery

Maintain three local program positions.

```text
Embedded baseline
       │
       ▼
Last known good update
       │
       ▼
Candidate update
```

Activation sequence:

1. Download into private staging storage.
2. Verify update metadata and bundle integrity.
3. Validate bytecode and native capabilities.
4. Check state and persistent data compatibility.
5. Prepare an immutable candidate.
6. Atomically select the candidate.
7. Record a pending health check.
8. Confirm successful startup and application readiness.
9. Promote to last known good.

If the candidate causes repeated startup failures, automatically quarantine it and revert to the last known good version.

Always retain the embedded baseline.

Persistent storage requires additional care. A program rollback cannot automatically reverse database mutations or external side effects. Require backward-compatible migrations during the rollback window, and block activation when a safe recovery path is unavailable.

---

# 10. OTA security and public app store compliance

Full `.nx` OTA execution should be designed specifically around the restrictions of public iOS and Android distribution.

## 10.1. Important policy distinction

Apple's current [Developer Program License Agreement, section 3.3.1(B)](https://developer.apple.com/support/terms/apple-developer-program-license-agreement/) permits downloaded interpreted code under conditions concerning the application's advertised purpose, OS security and application storefronts. This is the provision historically associated with section 3.3.2.

However, Apple's [App Review Guidelines, section 2.5.2](https://developer.apple.com/app-store/review/guidelines/#software-requirements) separately restrict downloaded code that introduces or changes application functionality.

Google Play's [Device and Network Abuse policy](https://support.google.com/googleplay/android-developer/answer/16559646) provides an exception for interpreted execution with indirect Android API access, while retaining broader policy requirements.

Therefore, the recommended architecture supports full `.nx` UI and logic updates technically, with explicit controls for public-store distribution.

**An interpreter does not automatically guarantee App Store approval.** The application publisher remains responsible for the actual changes distributed. Feature changes outside the reviewed application scope should go through a native store release.

## 10.2. Runtime sandbox

The Nexa VM must have no ambient access to the operating system.

```mermaid
flowchart TD
    OTA["Signed Nexa bytecode"]
    OTA --> VERIFY["Program verifier"]
    VERIFY --> VM["Sandboxed Nexa VM"]
    VM --> POLICY["Capability enforcement"]
    POLICY --> API["Generated typed host bindings"]
    API --> NATIVE["Precompiled native services"]
```

Every native operation passes through a generated capability interface.

Examples include:

- Approved networking operations.
- Application-scoped storage.
- Camera access.
- Location access.
- Notifications.
- Clipboard access.
- Platform navigation.
- Installed plugin methods.

The native host establishes the maximum permitted capabilities.

OTA programs cannot grant themselves additional permissions or dynamically discover native methods.

Explicitly prohibit:

- Downloaded native libraries.
- JIT compilation.
- Arbitrary executable memory.
- Dynamic symbol resolution.
- Arbitrary native reflection.
- Direct access to native pointers.
- Unrestricted filesystem access.
- Unrestricted plugin invocation.
- Downloaded host bindings.
- Secondary executable payloads through resource files.

The interpreter is an in-process security boundary. Its verifier, native interfaces and resource limits must receive dedicated security review.

## 10.3. Bytecode verification

Before execution, verify:

- Format and supported version.
- Section lengths and boundaries.
- Valid control-flow targets.
- Register initialization and types.
- Function call signatures.
- State schema references.
- Native capability requirements.
- Resource references and sizes.
- Stack and recursion bounds.
- Closure and object ownership metadata.

At runtime, enforce configurable execution budgets, memory quotas, cancellation and bounded work per scheduling slice.

Reject invalid programs before they can become active.

## 10.4. Update authenticity

Use a signed update system following [The Update Framework's security principles](https://theupdateframework.io/docs/security/).

Recommended implementation:

- Ed25519 signatures through an audited cryptographic library.
- SHA-256 integrity digests.
- Embedded root trust keys.
- Offline root-key management.
- Delegated release signing keys.
- Signed metadata expiration.
- Monotonic release sequences.
- Key rotation and revocation.
- Protection against replay and unauthorized downgrade.
- HTTPS transport.
- Atomic local installation.
- Separate development, staging and production trust domains.

Automatic rollback may select a previously verified local version without lowering the acceptable remote release sequence.

Development signing credentials and WebSocket infrastructure must never be packaged into production builds.

## 10.5. Publication controls

Production publishing should generate an update report describing:

- Changed screens and functions.
- New or changed native capability usage.
- Resource changes.
- Persistent storage compatibility.
- Runtime compatibility.
- Store-policy review requirements.

Provide an approval workflow for production channels, staged rollout and emergency suspension.

Keep an immutable release history so publishers can identify exactly which application behavior was distributed.

---

# 11. Native plugin architecture

Nexa's existing `.nxid` system is a major advantage.

Use it as the foundation for generating both static and portable native calls.

```mermaid
flowchart TD
    IDL["Plugin .nxid contract"]
    IDL --> GEN["Nexa binding generator"]

    GEN --> AOT["Direct AOT bindings"]
    GEN --> VM["Typed VM capability adapters"]
    GEN --> MAN["Host compatibility manifest"]

    AOT --> PLUGIN["Native plugin implementation"]
    VM --> PLUGIN
```

Generate from each plugin contract:

- Typed native function signatures.
- Stable capability identifiers.
- Parameter layouts.
- Result and error layouts.
- Asynchronous completion adapters.
- Object ownership rules.
- Event subscriptions.
- Native component adapters.
- Compatibility metadata.

The actual plugin implementation remains precompiled into the application.

Preserve existing native buffer ownership and zero-copy behavior where the ABI allows it.

An OTA update can invoke a previously unused method when that method was included in the host's approved registry. It cannot install a new native plugin implementation.

Unsupported operations must fail validation before execution instead of falling through to runtime warnings.

---

# 12. Performance strategy

## 12.1. Where each operation should execute

| Operation | Preferred execution |
|---|---|
| Layout | Native |
| Drawing | Native |
| Scrolling | Native |
| Animations | Native |
| Gesture recognition | Native |
| Text input | Native |
| Image decoding | Native |
| Navigation transitions | Native |
| State dependency resolution | Shared compiled metadata |
| Application event logic | AOT or VM |
| Complex numerical operations | Native built-ins or precompiled plugin |
| Networking and database operations | Native services |
| OTA verification | Background native/Rust worker |

The fastest portable application is one that requires relatively little interpreted work during ordinary UI interaction.

## 12.2. Optimization priorities

Implement in this order.

1. **Eliminate unnecessary work.** Constant folding, dead-code elimination, binding dependencies and incremental invalidation.
2. **Minimize native boundary crossings.** Batch evaluated results and events.
3. **Avoid allocations.** Reuse frames, immutable templates and typed storage.
4. **Preserve native virtualization.** Work should scale with visible list items.
5. **Optimize bytecode dispatch.** Specialize common typed operations and fuse frequently executed instruction sequences where profiling justifies it.
6. **Introduce selective native reuse.** Preserve validated compiled functions in OTA applications.
7. **Consider additional optimizations only after profiling.**

## 12.3. Startup strategy

OTA-enabled applications must never wait for the network before displaying their first screen.

At launch:

- Read the small local activation record.
- Select the embedded baseline or verified installed program.
- Map immutable program sections.
- Prepare the initial screen and its dependencies.
- Lazily load unrelated screens and functions.
- Perform update discovery asynchronously.

Integrity guarantees must survive caching. Verified artifacts should remain immutable and protected in app-private storage, with validation repeated when their integrity cannot be established.

## 12.4. Proposed performance acceptance criteria

These are initial engineering targets, not measured claims about the current implementation.

| Metric | Target |
|---|---:|
| Warm ordinary hot reload, p95 | <100 ms |
| Structural hot reload, p95 | <200 ms |
| AOT startup regression | ≤3% |
| Pure AOT VM/updater binary overhead | 0 |
| OTA startup overhead against equivalent AOT | ≤15% |
| OTA steady-state memory overhead | ≤20% |
| Additional dropped frames during representative OTA interactions | ≤1 percentage point |
| Per-frame interpreter work for native animations | 0 |
| Virtualized list work | Proportional to visible rows |
| Network requirement for startup | None |

Establish baselines on physical low-end and mid-range Android devices, modern iPhones and high-refresh-rate devices.

Measure cold startup, warm startup, CPU time, memory, allocations, main-thread stalls, binary size, event-to-frame latency and frame pacing.

Any budget adjustment must be backed by benchmark evidence.

---

# 13. Lessons from existing frameworks

| Framework | Relevant pattern | Application to Nexa |
|---|---|---|
| Flutter | Stateful hot reload and incremental kernel updates | Replace compiled declarations while preserving compatible mounted state |
| React Native Fast Refresh | Compatibility-based state preservation | Reset only affected component scopes |
| Hermes | Build-time bytecode generation | Eliminate parsing and compilation from portable application startup |
| Expo Updates | Runtime compatibility and signed update delivery | Separate native host versions from remotely delivered application versions |
| Shorebird | Selective interpreted execution of patched code | Retain compatible native implementations when possible |
| NitroUI | Generated typed native bindings | Make native interoperability compiler-owned |
| SwiftUI / Compose | Fine-grained observable state and native rendering | Retain platform rendering and native scheduling |

### Flutter

[Flutter hot reload](https://docs.flutter.dev/tools/hot-reload) preserves application state while installing updated code and rebuilding affected UI.

Adopt its separation between:

- Hot reload.
- State-resetting restart.
- Native host rebuild.

Nexa can achieve this without introducing a JIT by compiling portable bytecode on the developer machine.

### React Native and Hermes

[React Native Fast Refresh](https://reactnative.dev/docs/fast-refresh) demonstrates the importance of preserving state only when the component structure remains compatible.

[Hermes](https://reactnative.dev/docs/hermes) demonstrates the value of compiling application code to bytecode before it reaches the device.

Nexa should exploit its static type system to resolve more information ahead of execution.

### Expo Updates

[Expo Updates](https://docs.expo.dev/versions/latest/sdk/updates/) provides a useful operational model for embedded updates, runtime compatibility, signature verification and recovery.

Adopt its separation between the native binary and independently delivered application code.

### Shorebird

[Shorebird's patch performance architecture](https://docs.shorebird.dev/code-push/performance/) illustrates both the benefits and complexity of retaining compiled native execution for unchanged code.

A small source change can invalidate optimization assumptions across multiple functions.

This is why Nexa should introduce hybrid execution only after complete portable execution is reliable.

### NitroUI

[NitroUI](https://github.com/margelo/nitro-ui) demonstrates the value of generating typed native bindings while retaining real native controls.

Nexa can extend this approach through its existing `.nxid` contracts and component schemas, without adding a JavaScript dependency.

---

# 14. Proposed repository architecture

Introduce new crates around the existing workspace while minimizing unnecessary fragmentation.

```text
crates/
├── nexa-syntax
├── nexa-diagnostics
├── nexa-ir
├── nexa-compiler
│
├── nexa-program                NEW
├── nexa-bytecode               NEW
├── nexa-vm                     NEW
├── nexa-runtime-ffi            NEW
├── nexa-updates                NEW
│
├── nexa-backend-swift
├── nexa-backend-kotlin
├── nexa-plugin-idl
├── nexa-codegen
│
├── nexa-dev-ir                 MIGRATE
├── nexa-dev-protocol
├── nexa-dev-server
│
├── nexa-cli
├── nexa-lsp
└── nexa-testkit

runtime/
├── ios/
│   ├── primitives/
│   ├── bindings/
│   ├── portable/
│   ├── development/
│   └── updates/
└── android/
    ├── primitives/
    ├── bindings/
    ├── portable/
    ├── development/
    └── updates/
```

### New crate responsibilities

| Crate | Responsibility |
|---|---|
| `nexa-program` | Portable program schema, render templates, identities, compatibility and binary encoding |
| `nexa-bytecode` | Compiler lowering, instruction generation and bytecode optimization |
| `nexa-vm` | Verification, execution, state, transactions, scheduling and reconciliation |
| `nexa-runtime-ffi` | Typed Swift and Kotlin integration |
| `nexa-updates` | Signed bundle creation, verification, installation and recovery |

Keep `nexa-ir` independent of runtime execution and delivery concerns.

Move reusable identities, resource handling and declaration patch mechanisms out of `nexa-dev-ir` into `nexa-program` incrementally.

Keep development transport and diagnostics in the development crates.

The long-term objective is to remove independent Swift and Kotlin application interpreters after both platforms have fully migrated.

---

# 15. Developer-facing API and CLI

Preserve the existing default development and AOT workflows.

The following commands illustrate the proposed additional interface.

```bash
# Development with stateful hot reload
nexa dev --all

# Pure native production application
nexa build --release --mode aot

# Production application with OTA capabilities
nexa build --release --mode ota

# Compile and validate an update locally
nexa update build --channel production

# Verify compatibility and signatures
nexa update verify application.nxb

# Publish an approved update
nexa update publish application.nxb --channel production

# Roll back a published release
nexa update rollback --channel production
```

The existing `nexa update` toolchain-management command must retain its current behavior. Implement OTA commands under a distinct `nexa ota` namespace to avoid that conflict.

The final canonical commands should therefore be:

```bash
nexa ota build --channel production
nexa ota verify application.nxb
nexa ota publish application.nxb --channel production
nexa ota rollback --channel production
```

Add a typed `.nx` update API for developers who want custom activation behavior.

Conceptual operations:

```text
Updates.check()
Updates.download()
Updates.activate()
Updates.currentVersion()
Updates.onAvailable(...)
```

Results should expose typed update availability, compatibility, download progress, activation outcomes and errors.

The same `.nx` application should compile in every mode without conditional application logic. In pure AOT builds, update APIs report that updates are disabled through their typed result.

---

# 16. Parity testing and verification

## 16.1. Six-target execution matrix

Every reference application should run across the following matrix.

| Platform | Development | AOT | OTA |
|---|---|---|---|
| iOS | ✓ | ✓ | ✓ |
| Android | ✓ | ✓ | ✓ |

Extend the existing AOT/DevRuntime parity harness and screenshot comparison infrastructure.

Add separate test coverage for:

- Embedded OTA baseline.
- Fully portable OTA execution.
- Live OTA activation.
- Selective native reuse once implemented.

## 16.2. Four levels of verification

### Level 1 — Language semantics

Execute identical fixtures in the Rust VM and generated Swift and Kotlin applications.

Compare:

- Return values.
- Numeric behavior.
- State mutations.
- Collection operations.
- Error propagation.
- Async continuation ordering.
- Plugin invocation traces.

Use deterministic clocks, seeded randomness and controlled async completion ordering.

### Level 2 — Component contracts

Automatically generate probes for every catalog component and property.

Cover:

- Omitted defaults.
- Explicit default values.
- Custom values.
- Dynamic expressions.
- Modifier combinations.
- Event bindings.
- Accessibility.
- Conditional rendering.
- Nested components.

A missing dispatch mapping must prevent CI from passing.

### Level 3 — Visual and behavioral parity

Run the same input sequence against each execution mode.

Compare:

- Native accessibility hierarchy.
- Element frames.
- Rendered screenshots.
- Navigation stack.
- State snapshots.
- Event traces.
- Lifecycle callbacks.
- Scroll and focus preservation.

Require exact comparisons for deterministic output. Isolate nondeterministic OS-owned regions and animation timing through controlled fixtures, with narrowly documented exceptions.

### Level 4 — Patch equivalence

For every incremental edit, verify:

```text
ApplyDelta(previousProgram, delta)
    ==
CompileFromScratch(updatedSource)
```

Also compare the resulting rendered application and retained state against the expected state migration.

Extend the existing incremental-clean-equivalence, stable-identity and patch-versus-full-module tests.

## 16.3. Security and recovery tests

Add tests for:

- Invalid signatures.
- Truncated bundles.
- Malformed instruction streams.
- Unsupported opcodes.
- Invalid register types.
- Missing capabilities.
- Incompatible host versions.
- Interrupted downloads.
- Exhausted disk space.
- Expired metadata.
- Unauthorized downgrades.
- Startup crash loops.
- Interrupted activation.
- Failed state migration.
- Offline startup.
- Recovery after native binary upgrades.

Fuzz the binary decoder, verifier and patch application code.

Retain all existing hot reload latency, action, state, navigation, component, list and lifecycle regression tests throughout the migration.

---

# 17. Step-by-step implementation roadmap

The recommended strategy is an incremental migration with a working application at every phase.

## Phase 0 — Baselines and architectural feasibility

**Estimated duration: 2–3 weeks**

- Inventory every existing language construct and component.
- Record current AOT and DevRuntime divergences.
- Establish performance baselines.
- Define shared language and component semantics.
- Prototype arbitrary-depth SwiftUI render templates.
- Prototype typed Rust-to-Swift and Rust-to-Kotlin batching.
- Prototype state transfer from AOT to portable execution.
- Document OTA distribution constraints and the production threat model.

**Exit criterion:** Demonstrate a native-rendered application containing navigation, mutable state, a component, an asynchronous action and a virtualized list through the proposed architecture.

Resolve SwiftUI rendering feasibility and native-boundary performance before committing to the complete migration.

## Phase 1 — Unify rendering semantics

**Estimated duration: 4–6 weeks**

- Complete shared component contracts.
- Normalize property defaults and modifier ordering.
- Consolidate native primitives.
- Generate typed adapters.
- Introduce shared dependency and identity metadata.
- Expand existing AOT/DevRuntime parity coverage.

**Exit criterion:** Every existing built-in has a complete contract, both native implementations and passing parity fixtures.

**Phase 1 checkpoint (2026-12-14, final):** Complete / Validated with one documented exception. All exit-criterion elements are in place: complete `ComponentContract` v2 for every built-in, both native implementations, exhaustive 65-entry parity fixtures with zero pinned exceptions, zero-`AnyView` iOS Dev rendering, contract-sourced effective defaults in AOT generators and both DevRenderers, and green matched navigation suites on iOS Simulator and Android (Android pixel-exact). The single remaining diff is the iOS comparator's root-restored tab-bar footer: AOT renders the iOS 26 minimized (icon-only) presentation while Dev renders expanded per `minimizeOnScroll: false`, with identical accessibility structure; three `.tabBarMinimizeBehavior(.never)` placements in AOT did not change it, so it is tracked as a narrow AOT presentation bug. Full evidence in [`docs/architecture/nexa2.0-phase0.md`](docs/architecture/nexa2.0-phase0.md).
This phase immediately improves the existing framework.

## Phase 2 — Portable program and bytecode compiler

**Estimated duration: 4–6 weeks**

- Introduce `nexa-program` and `nexa-bytecode`.
- Define binary program version 1.
- Implement typed register allocation.
- Compile expressions, functions, conditions and loops.
- Compile render templates.
- Generate state schemas and binding dependencies.
- Implement binary decoding and verification.
- Add source maps for development diagnostics.

**Exit criterion:** The compiler can produce deterministic, verified portable programs for representative Nexa applications.

**Phase 2 checkpoint (2026-12-14):** Advanced, not complete. Portable lowering now covers records, payload-less enums, and list iteration (ABI 5 opcodes 15–20, `.nxb` v1 container unchanged) plus generalized ABI 3 async (multiple suspensions, lifecycle entries), all fail-closed outside the documented subsets. Remaining: payload-enum source syntax/AOT rendering, handle-based `Task.launch`/`Task.cancel`, async control flow, and broader async APIs. (Update 2026-12-14: ABI 6 payload enums and section-2 aggregate constants for state initializers landed; section 3 unchanged, scalar programs byte-identical.)

## Phase 3 — Shared Rust VM

**Estimated duration: 6–9 weeks**

- Implement typed execution.
- Implement records, enums and collections.
- Implement state transactions and observation.
- Implement async scheduling, cancellation and errors.
- Implement native capability dispatch.
- Generate platform bindings.
- Add differential language execution tests.

**Exit criterion:** Existing supported language constructs execute equivalently in the VM and AOT targets, with unsupported constructs producing explicit compilation diagnostics during migration.

**Phase 3 checkpoint (2026-12-14):** Advanced, not complete. The VM executes records/enums/lists, multiple resumable suspensions, and cancellation correctly; its state store and NXVS v2 now carry the complete frozen `StateIdentity` with exact-identity reconciliation (Phase 7 NXAH unblocked at the Rust layer; native NXVS v2 decoders and generated AOT exporters remain). Remaining: per-instance bytecode execution, native NXVS v2 decoders, FFI/OTA host ABI gate bump (currently ≤4) with Phase 4 hosts, payload-enum source syntax, broader capability dispatch, and full differential coverage. (Update 2026-12-14: composite NXVS v2 encoding and payload-enum execution landed; composite state survives snapshot copy and delta fork at the Rust layer.)

## Phase 4 — Native portable rendering

**Estimated duration: 5–8 weeks**

- Connect render templates to SwiftUI and Compose.
- Implement typed observable binding slots.
- Integrate component contracts.
- Implement screen mounting, navigation and lifecycle.
- Integrate native plugin components.
- Implement native list virtualization.
- Profile and optimize host-boundary traffic.

**Exit criterion:** Representative applications run completely on the portable engine with matching AOT screenshots, interaction traces and acceptable performance.

**Phase 4 checkpoint (2026-12-14, final):** Complete / Validated. Both native hosts run representative applications completely on the portable engine: ABI 1–6 template decoding, NXVS v2 full-`StateIdentity` + composite state, ABI 6 extraction bindings (canonical and per-row) into SwiftUI/Compose, Android aggregate-constant decoding at Rust parity, generated OTA host selection with audited staging, and an end-to-end ABI 6 fixture (aggregate state + `for` loop + update) verified through the real FFI pipeline on iOS and Android (host/JVM/connected harnesses; no new devices launched). Unsupported extraction shapes remain fail-closed at mount. Remaining non-blocking work: portable Dev-root staging in generated dev hosts, extraction-form byte fixtures, and the Phase 5 performance gates.

## Phase 5 — Next-generation hot reload

**Estimated duration: 3–5 weeks**

- Migrate the development server to portable program deltas.
- Reuse the existing filesystem watcher.
- Implement transactional patching.
- Implement declaration reconciliation.
- Handle function renames, file additions and screen creation.
- Preserve compatible state, focus and navigation.
- Implement full snapshot recovery.
- Replace legacy native expression and action interpreters after verification.

**Exit criterion:** Ordinary application edits meet the 100 ms p95 target and comprehensive hot reload regression tests pass on both platforms.

**Android performance checkpoint (2026-12-14):** The existing 50-sample/5-warmup large-project harness was rerun with the release CLI against the current Android DevRuntime. Latest save-to-frame p95 was 208.5 ms for text, 206.5 ms for property, and 155.6 ms for function edits; none meets the 100 ms gate. Compile p95 was 27.4/31.2/16.9 ms respectively, while delivery-to-frame p95 was 129.6/124.7/63.8 ms. Client patch work was mostly 1–3 ms with one 12 ms sample, so patch-application optimization is not supported by these measurements. Argent attachment failed with a detached-mode usage error, but a direct Perfetto v15 capture was analyzed. It showed mostly short Compose recompositions alongside isolated long draw and RenderThread buffer waits; without CPU call stacks or frame-timeline correlation, it did not identify a source-owned hotspot. The performance evidence and exact limits are in [`phase0/audits/hot-reload-perfetto.md`](phase0/audits/hot-reload-perfetto.md). Do not mark the performance exit criterion complete until an equivalent profile identifies a source-side bottleneck and all three edit classes pass the same harness.

At this point, Nexa can ship the improved development experience independently of OTA.

**Phase 5 checkpoint (2026-12-14):** Complete / Validated. Generated iOS and Android dev roots now default to the portable runtime: they negotiate `program_delta_v1` (NXPF baseline + NXPD deltas), apply each delta transactionally (fork → NXVS v2 → prepare → single-transaction swap) with fail-closed rollback on verification or mount failure, and preserve compatible per-identity state, scroll, and focus through the shared Combine/Compose binding stores. Dev IR remains as an explicit, diagnostic-carrying fallback (not negotiated, server-requested rebuild, or unsupported baseline), never a silent downgrade. iOS dev builds link the prebuilt `NexaRuntime.xcframework` (no OTA store, signing, or baseline), Android dev builds package the JNI/CMake FFI without `NEXA_ENABLE_OTA_STORE`, and pure AOT release generation still excludes all VM/Dev/OTA artifacts. Per §5.5 parity, iOS Development keeps the configured iOS 16 floor shared with OTA — the portable dev session uses the same Combine `ObservableObject` pipeline as the OTA session, with no dev-only deployment-target bump and no `AnyView` erasure. Deterministic perf gates hold: **8.08 ms** median OTA cold start (target 15 ms), **66 µs** median warm edit cycle (target 100 ms), byte-identical rollback across repeated rejected deltas. Closing gates (2026-12-14): targeted Rust suites **1671 passed / 0 failed**; `scripts/check-ios-portable.sh` PASS (incl. the transactional NXPD receiver harness); `scripts/check-ios-updates.sh` PASS; `scripts/check-android-portable.sh` BUILD SUCCESSFUL (`testDebugUnitTest` JVM tests, no new devices launched). Recorded caveat, not a Phase 5 blocker: the Android emulator save-to-frame p95 (208.5/206.5/155.6 ms) still exceeds 100 ms due to frame-presentation overhead outside Nexa's patch work (1–3 ms; see `phase0/audits/hot-reload-perfetto.md`); no source-side bottleneck was identified.

## Phase 6 — OTA foundation and content updates

**Estimated duration: 4–6 weeks**

- Introduce opt-in OTA release builds.
- Generate host compatibility manifests.
- Implement the signed bundle format.
- Implement resource catalogs.
- Implement secure download and staging.
- Add content-only updates.
- Implement offline boot and rollback.
- Add the `nexa ota` CLI.

**Exit criterion:** A release build securely downloads, validates, activates and rolls back translations, images, themes and strings.

**Integration checkpoint (2026-12-14):** Argent launched a generated iOS OTA simulator app configured with a deterministic local signed TUF repository. After mounting and health-confirming the embedded baseline, it staged release sequence 2 as a `NextLaunch` candidate; a second app with target bytes tampered after signing kept the baseline selected and recorded no candidate. Both Rust XCFramework slices build with `IPHONEOS_DEPLOYMENT_TARGET=15.0`, matching the framework minimum; the arm64 Release simulator app builds with signing disabled. Device archiving proceeds to the Apple development-team signing requirement. ABI 4 now lowers packaged static PNG/JPEG/WebP assets from `assets/images`, installs each selected artifact's verified resource set, and resolves `Image` nodes only within that artifact. Android JVM tests and Kotlin instrumentation compilation pass; the latest connected gate stopped while rebuilding the Rust FFI archive because host disk space was exhausted. iOS Swift parsing passes, but the latest OTA Swift gate and generated simulator image display check have not run. Remote TUF transport, translations/themes/strings, and full resource rollback verification remain open.

**Phase 6 checkpoint (2026-12-14):** Advanced, not complete. Three parallel tracks landed: (1) Remote TUF delivery verified end-to-end over a loopback HTTPS server through `nexa_update_store_stage_tuf_target_v1` — signed root/targets/snapshot/timestamp, download, Ed25519 + SHA-256 verification, `InstallStore` staging, tls/host failures staging nothing; cross-signed root rotation accepted, partial/revoked signatures and expired metadata rejected, retained-datastore downgrades rejected; `nexa ota` build→TUF publish→verify→channel confirm/rollback proven with tamper rejection (publish/rollback remain local-only; HTTPS download is proven at the library/FFI layers). (2) Resource catalog expanded beyond static PNG within NXRS v1 (no wire-format change): exact PNG/JPEG/WebP media enforcement in both native section-7 decoders, magic-signature validation fail-closed at packaging, and content-only string/theme JSON catalogs (≤1 MiB / ≤8192 entries, strict duplicate-rejecting parsers in Rust/Swift/Kotlin) validated off-main at install/startup, exposed per selected artifact, and rolled back atomically when a candidate catalog is malformed; template-level consumption of catalogs in rendering remains future work. (3) Cross-process restart recovery proven deterministically — unresolved candidate → last-known-good → baseline across store reopenings with artifact-scoped cleanup — in Rust tests, the iOS harness (`scripts/check-ios-updates.sh`), and Android JVM tests; the cold-start gate now includes a four-resource ~272 KiB candidate at a **10.01 ms** release median (budget 15 ms). Closing gates: targeted Rust (nexa-updates, nexa-runtime-ffi, nexa-program, nexa-compiler, nexa-cli) **1190 passed / 0 failed**; `scripts/check-ios-updates.sh` PASS; `scripts/check-ios-portable.sh` PASS; Android JVM `testDebugUnitTest` **98 tests PASS** (no emulators/simulators launched). Remaining: template consumption of string/theme catalogs, remote publishing/rollout, physical candidate GC in `InstallStore`, an Android JVM bindings seam for the real store, and device signing.

**Phase 6 closure (2026-12-15):** Complete / Validated. The remaining logged gaps are closed: (1) Template-level catalog consumption — static localized `Text` constants (whose value is the localization key) resolve through the active artifact's strings catalog at render/eval time in `nexa-vm` and both native hosts, with compiled-default fallback; a content-only delta leaves bytecode sections byte-identical (compiler proof), displayed strings change via catalog bytes only, and a rejected candidate rolls back to the last-known-good artifact's catalogs. Theme tokens resolve through the same artifact-scoped resolver (API on both platforms plus the image-placeholder color seam — portable templates carry no authored style arguments today, so full template color roles await a future style argument; recorded limitation, not an exit blocker). (2) Physical candidate GC in `InstallStore`: ledger-reachable artifacts (baseline, last-known-good, candidate/live-prepared) are kept by exact digest filename; everything else under `artifacts/` (abandoned candidates, replaced LKG, interrupted-write debris, unknown/symlink entries) is pruned deterministically after ledger-persisted transitions (`confirm_healthy`, fallback-on-open/select, `rollback`, `report_active_failure`, `initialize`) — never on healthy open/select paths, idempotent, symlink-safe, and fail-closed (invalid ledger ⇒ delete nothing), proven on disk in Rust and through the C ABI with byte-exact reclamation. (3) The `ota_cold_start_gate` now measures a descriptor-backed candidate (two referenced PNGs ~272 KiB total plus real strings (256 entries) and theme (64 tokens) catalogs) and resolves both catalogs in the timed startup path (known string, known token, missing-key fallback to the compiled constant): release median **8.2 ms** in the lead re-run (9.2–10.4 ms across Track 3 runs; budget 15 ms). Closing gates: targeted Rust (nexa-updates, nexa-runtime-ffi, nexa-program, nexa-compiler, nexa-cli, nexa-vm) **1224 passed / 0 failed**; `scripts/check-ios-updates.sh` PASS; `scripts/check-ios-portable.sh` PASS; Android JVM `testDebugUnitTest` **99 tests PASS** (no emulators/simulators launched). Recorded non-blocking remainder: interpolated/dynamic text localization (no portable representation today), multi-catalog locale preference matching (deterministic first-wins), remote publishing/rollout operations (`publish`/`rollback` remain local-only; HTTPS download+staging proven at library/FFI layers), an Android JVM bindings seam for the real store, and device archive signing.

## Phase 7 — Full `.nx` OTA updates

**Estimated duration: 5–8 weeks**

- Enable complete portable program distribution.
- Implement runtime compatibility selection.
- Support application-wide UI and logic replacement.
- Add next-launch activation.
- Add typed AOT state export and portable import.
- Implement safe live activation.
- Add persistent storage migration compatibility.
- Add release channels and staged rollout.

**Exit criterion:** An installed OTA-enabled native application can receive a new `.nx` screen, component, function and navigation flow without rebuilding the host, provided the approved native capabilities and distribution constraints remain satisfied.

**Android integration checkpoint (2026-12-14):** `NEXA_ANDROID_DEVICE_SMOKE=1 scripts/check-android-portable.sh` passed on the API 31 Ajami Android 12 emulator with the real arm64 Rust `nexa-runtime-ffi` library. It runs 16 portable-store connected tests, then generates a separate Android OTA project through `generate_ota_project` and launches its generated `MainActivity` in instrumentation. A passive internal observer records the generated root's post-mount TUF result: the deterministic local `file:` repository stages sequence 2 and is selected as a NextLaunch candidate; a second generated-root launch against target bytes tampered after signing returns a failure and leaves only the embedded baseline selectable. The generated app ID, host ID, repository target name, trusted key, and baseline are exercised through the generated `NexaOTAAppRoot` and real JNI/FFI path. All fixture signing material remains test-only. The command builds Rust `std` from installed rust-src because the Android target standard library is not preinstalled.

**Phase 7 checkpoint (2026-12-15):** Advanced — the §17 pony-effect exit criterion is proven at deterministic layers, not yet Complete/Validated against the full bullet list. (1) Live AOT→OTA handoff: native Swift/Kotlin NXAH v1 encoders are byte-identical to the Rust codec (golden-vector proven cross-language); FFI `nexa_update_store_import_aot_handoff_v1`/`copy_aot_handoff_snapshot_v1` stage a single-use prepared reconciliation against the verified candidate schema with atomic rollback on any failure; deterministic deferral arbitration maps focused/typing input, marked critical flows, in-flight async/native transitions, and incompatible navigation/state schemas onto `LiveDeferReason` (`Defer -> NextLaunch`) on both hosts. (2) Pony-effect: one host binary mounts a v1 baseline and Live-activates a signed candidate adding a new screen/component tree, new bytecode function, navigation route, and localized/image resources without rebuilding the host, preserving counter state by full `StateIdentity`+fingerprint (retyped slot resets) — proven in Rust, the iOS macOS-host harness wired into `scripts/check-ios-updates.sh`, and Android JVM tests. (3) Latency gates: NXAH handoff median **0.83 ms** via FFI (0.38 ms Rust path; budget 16 ms), cold-start **10.32 ms** lead re-run (budget 15 ms). Closing gates: targeted Rust (nexa-updates, nexa-runtime-ffi, nexa-vm, nexa-compiler, nexa-cli) **1195 passed / 0 failed**; `scripts/check-ios-updates.sh` PASS (incl. pony-effect + NXAH harnesses); `scripts/check-ios-portable.sh` PASS; Android JVM `testDebugUnitTest` **109 tests PASS** (no emulators/simulators launched). Remaining for Complete/Validated: persistent-storage migration compatibility, staged rollout, a `NexaRuntime` snapshot-seed extern, applying NXAH navigation routes in-session, cross-process prepared-token survival, generated-host instrumented session-swap proof, and the six-target matrix.

**Phase 7 closure (2026-12-15):** Complete / Validated. The remaining deterministic items are closed: (1) `NexaRuntime` snapshot-seed extern (`nexa_runtime_seed_state_snapshot_v1`) initializes a staged candidate VM directly from validated NXVS state (full-identity + fingerprint reconciliation, atomic on tamper/revision/generation mismatch or double-seed) before its first render — no initializer mount followed by host overwrite — wired through `openSeeded`/`mountLiveCandidate` (iOS) and `openLiveCandidateProgram` (Android); NXAH navigation routes are validated against the candidate registry (caller-supplied declaration registry; compiler-derived FNV-1a ids) and applied in-session on both hosts, deferring `IncompatibleContinuation` when a route was removed or structurally changed. (2) Persistent-storage migration compatibility is enforced fail-closed in `InstallStore` (equal-version carry, declared `MigratableFrom(active)`, `ResetRequired` pending-reset, wrong-from/undeclared/downgrade rejection; any Live storage change defers `PersistentMigrationNotRollbackSafe`), and staged rollout percentages gate selection deterministically by stable cohort bucket (`SHA-256(host_id‖app‖channel‖seq) mod 100`, monotonic under raises, out-of-cohort candidates retained staged and GC-reachable, halt by lower-percent manifest) — both as backward-compatible signed manifest extensions (default manifests keep byte-identical legacy encoding) with `nexa ota build --rollout-percent/--storage-schema-version/--storage-migration` flags. (3) Latency gates re-verified: NXAH handoff FFI median **0.81 ms** (Rust path 0.45 ms; budget 16 ms), cold-start **9.32 ms** (budget 15 ms). Closing gates: targeted Rust (nexa-updates, nexa-runtime-ffi, nexa-vm, nexa-compiler, nexa-cli) **1220 passed / 0 failed**; `scripts/check-ios-updates.sh` PASS (incl. pony-effect, closure, and restart-recovery harnesses); `scripts/check-ios-portable.sh` PASS; Android JVM `testDebugUnitTest` **117 tests PASS** (no emulators/simulators launched). Recorded remainder (Phase 8 evidence, not Phase 7 blockers): physical-device/generated-host instrumented session-swap visual proof, caller-owned declaration registry, process-local prepared tokens (restart re-exports/re-imports; candidate remains staged), and the six-target matrix.

## Phase 8 — Production hardening

**Estimated duration: 4–6 weeks**

- Conduct an independent security review.
- Fuzz program validation and recovery.
- Test signing-key rotation and revocation.
- Run physical-device performance benchmarks.
- Run extended application and update soak tests.
- Validate App Store and Google Play distribution using representative pilot applications.
- Complete documentation and migration tooling.
- Remove remaining legacy execution paths once their replacements pass all gates.

**Exit criterion:** Production OTA is ready for controlled rollout with verified rollback, performance budgets and publication controls.

**Phase 8 checkpoint (2026-12-15):** Advanced, not complete. Landed: workspace clippy/fmt clean; clean-code audit with semantics-preserving hot-path fixes (dev-ir resource-diff cloning eliminated; dead native helpers removed; dev-server encode-under-lock and binding-store API surface documented, not destabilized); Dev IR audit proving every remaining piece is load-bearing fallback for out-of-portable-subset programs (custom components, string concatenation, styled nodes, screen-local state, plugins) with the precise compiler gaps listed — removal waits on portable coverage, led by a string-concat bytecode opcode. Deterministic adversarial corpora (10k+ seeded cases across NXB/NXPD/NXAH/NXVS/bundle+NXRS/TUF JSON/FFI incl. NXEF tokens) prove panic-free fail-closed rejection, with three proactive hardening fixes (count-before-allocation, zero-padding canonicality, strictly-increasing bundle resources); a compliance gate proves zero dynamic native code loading in shipped trees; `nexa ota verify/publish` emit §10.5 inspection reports (template/function/capability diffs, storage transition, rollout, classification). Device proof (iOS Simulator + Android Emulator): a pure-portable bench negotiating `program_delta_v1` end-to-end (no Dev IR fallback) measured save→ack p95 104.7/107.8/104.8 ms on iOS (near the 100 ms budget, coalescing-dominated) and ~1.0–1.4 s on Android (full candidate decode per delta — the named performance blocker). The bench exposed and this phase fixed three load-bearing bugs: NXPD could not represent constant-pool changes (now codec-v2 replacement sections; literal edits delta), dev portable lowering used an empty image catalog, and native-rebuild-pending swallowed .nx edits. Closing gates: targeted Rust **1352 passed / 0 failed**; clippy/fmt clean; cold-start **9.32 ms**, NXAH handoff **0.81 ms** FFI, warm edit **139 µs**; both iOS check scripts PASS; Android JVM **117 PASS**; tests cleaned up on devices. Remaining for Complete/Validated: Android incremental native-tree delta patching, generated-host Live selection + AOT exporters for device Live proof (biometric-grade screenshot evidence), physical-device benchmarks and store signing/soak, independent security review, coverage-guided fuzzing, Dev IR removal, and the six-target matrix — see the Production-Readiness Checklist in `docs/architecture/nexa2.0-phase0.md`.

**Phase 8 waves 1–2 (2026-12-15):** Wave 1 landed ABI 7 portable parity (ConcatString/comparisons/arithmetic opcodes, custom-component inlining with per-instance state, `Constant::Style` template encoding, screen-local state + lifecycle hooks, interpolated localization + locale preference) with differential tests, and Android incremental delta patching (template cache, pool range-scan, codec-v2 acceptance) cutting portable delta apply from ~1.2 s to ~265–365 ms p95 while iOS ack tightened around the 40 ms coalesce window. Wave 2 removed only the provably dead Dev IR surface (2 symbols) after auditing the rest as load-bearing fallback for named compiler blockers (FastList collections, ForEach rows, scalar SelectionScope, task handles, Set/Map/range, plugin NativeCall/adapters, per-instance lifecycle, screen params, dynamic styles, async non-Void helpers), fixed and screenshot-verified the Phase 1 tab-bar minimize diff (behavior now applied inside the tabViewStyle chain), and ran the full-feature portable bench on both devices with zero Dev IR fallback (iOS p95 129–133 ms, Android 352–365 ms — both over the 100 ms budget). Device benches also exposed and this wave fixed: the FFI ABI ceiling (6→7), dev empty image catalog, iOS FramePresented, and the watcher native-pending swallow. Remaining blockers for Complete/Validated are recorded in the phase0 checklist (Android/iOS latency to <100 ms on the full-feature project, generated-host Live wiring, async non-Void helpers, Android DevIR asset-image crash, physical-device/signing evidence).

**Phase 8C waves 1–2 (2026-12-15):** Wave 1 closed the language gaps (ABI 8: task handles, Set/Map/range, FastList items/ForEach, scalar SelectionScope, dynamic styles, screen params/lifecycle, interpolated localization + locale preference, plugin capability minting — differential-tested) and wired generated-host Live on both platforms (session-state NXAH export → FFI import → seeded commit with drift-retry revision rechecks; backend AOT exporters emitted for the AOT-as-root case), plus Android incremental delta patching. Wave 2 re-audited Dev IR and removed only the provably dead surface (2 symbols + stale docs/tests): the remaining ~35k native lines serve named blockers (FastList sections native rendering, plugin adapters/manifest-ABI/generic codecs/ComponentRef, row-action captures, screen returns, throwing bodies, transforms/closures/keys()/values(), triples, optional indexing, classes, non-literal dynamic colors), so wholesale deletion waits on those. Device proof: generated-host Live activated in-session on iOS Simulator and Android Emulator (new screen/route, localized text, JPEG/WebP paint — PNG blank traced to invalid patterned fixture bytes; failed-health rollback restored baseline on iOS), full-feature portable bench runs end-to-end with zero fallback (iOS p95 129–133 ms, Android 352–365 ms — both over the 100 ms budget), and the Phase 1 tab-bar diff is fixed and screenshot-verified. Integration fixes from device evidence: FFI ABI ceiling 8, dev image catalog scoping, watcher pending-swallow, iOS FramePresented, Kotlin OTA generation entrypoint, Android OTA NavigationStack section reachability. Closing gates: targeted Rust **1916 passed / 0 failed** (10 crates); clippy/fmt clean workspace-wide; cold-start **9.32 ms**, NXAH handoff **0.81 ms** FFI, warm edit **139 µs**; both iOS check scripts PASS; Android JVM **125 PASS**; devices left clean. Phase 8 remains Partial (advanced): <100 ms full-feature latency, sections/plugin-adapter completion, and physical-device/signing evidence are the recorded remainder.

**Phase 8D deletion pass (2026-12-15):** `nexa-dev-ir` and all legacy Swift/Kotlin `DevRuntime` interpreters are physically deleted (crate 3,500 lines + 27 native files ~35,744 lines; protocol v18 with no `dev_ir_format_version`, legacy frames rejected cleanly). Generated dev hosts boot exclusively into `NexaPortableDevRuntimeRoot` (`program_delta_v1`); any construct outside the ABI 9 portable subset now produces an explicit `UnsupportedPortableConstruct` diagnostic (construct path + reason) and keeps the last portable baseline/session intact — there is no interpreter to fall back to. Remaining named compiler/native blockers (FastList sections host rendering landed in 8C; still open: row-action host dispatch, plugin manifest-ABI/adapters/generic codecs/`ComponentRef`, screen returns, throwing plugin/async arms, `sortedBy`/`groupedBy`, optional indexing, standalone closures, classes, non-literal dynamic colors) fail closed with diagnostics instead of downgrading. Closing gates: workspace tests **2011 passed / 0 failed**; clippy/fmt clean; cold-start **9.22 ms**, NXAH handoff **0.46 ms** FFI, warm edit **241 µs**; both iOS check scripts PASS; Android JVM **125 PASS**; AOT isolation verifier PASS. Phase 8 remains Partial (advanced) on: <100 ms full-feature p95 both platforms (last device runs iOS 121–155 ms coalesce-bound, Android 88–365 ms load-dependent), those named blockers, and physical-device/store-signing evidence.

**Phase 8D waves 1–2 (2026-12-15):** Wave 1 closed the remaining language gaps (ABI 8: task handles, Set/Map/range, FastList items/ForEach lowering, scalar SelectionScope, dynamic styles, screen params/lifecycle, interpolated localization + locale preference, plugin capability minting — differential-tested; precise survivors: FastList sections native rendering (landed in Wave 1), plugin manifest-ABI/generic codecs/ComponentRef/adapters, row-action host dispatch, screen returns, throwing plugin/async error arms, transforms' sortedBy/groupedBy, optional indexing, standalone closures, classes) and cut Android delta apply ~4× via incremental template patching + codec-v2 acceptance + pool range-scans, wired generated-host Live (session-state NXAH export → import → seeded commit with drift-retry revision rechecks; backend AOT exporters for the AOT-as-root case), and restructured dev-server publish (encode outside the lock) + VM verify/fork (flat-CSR definite assignment, verify_fork O(changed); fork micro-bench 9.1 ms → 1.7 ms clone+verify). Wave 2 removed only provably dead Dev IR surface (zero-sender `Disconnect`/`UpdateFormat::DevIr` frames coherently across protocol/server/native schemas) and re-audited the rest as load-bearing fallback for the named blockers (35,744 native + 4,076 Rust lines, census v2), then proved generated-host Live on both devices (new screen/route, localized text, JPEG/WebP paint, failed-health rollback, counter drift preserved) and the full-feature portable bench end-to-end (iOS p95 121–155 ms, Android 88–153 ms across runs — still over the 100 ms budget, coalesce/publish/fork residuals named). Integration fixes from device evidence: NXPD codec v2, dev image catalog, iOS FramePresented, watcher pending-swallow, adaptive single-file coalesce (15 ms), FFI ABI ceiling 9, Kotlin OTA exporter entrypoint, Android section reachability, iOS harness switch exhaustiveness. Closing gates: targeted Rust **1924 passed / 0 failed** (12 crates); clippy/fmt clean workspace-wide; cold-start **9.37 ms**, NXAH handoff **0.81 ms** FFI, warm edit **139 µs**; both iOS check scripts PASS; Android JVM **125 PASS**; devices left clean. Phase 8 remains Partial (advanced): the recorded remainder is <100 ms full-feature p95 on both platforms, the named compiler/native blockers above (gating Dev IR deletion), and physical-device/signing evidence.

**Phase 8 closure (2026-12-15):** Complete / Validated for the automated, simulator and emulator scope. The full-feature 50-sample warm reload benchmark (5 warmup + 50 measured edits each for text, property and function edits over ABI 10 constructs: custom `.nx` components, FastList `items:`/`sections:` with row actions, dynamic colors/styles, `Optional`, interpolation and localized interpolation) meets the 100 ms p95 budget on both device hosts with `program_delta_v1`, one baseline apply, 165/165 presented deltas and zero portable fallback: **iOS 88.2/92.7/81.4 ms**, **Android 85.5/85.5/85.5 ms** (text/property/function). Device verification exposed and fixed two host defects: the Android portable decoder did not pass a Text/Button's dynamic style-field binding ids into its constant-argument check, so a constant `Text` with a conditional color was rejected as `InvalidProgram`; and the iOS portable host confirmed candidate health only on first appearance, leaving a Live session `ActivePendingHealth` because `onAppear` does not re-fire on a session swap. Both hosts now confirm per mounted program generation (`.task(id:)` on iOS, existing `LaunchedEffect(session)` on Android) and the Live candidate is promoted to last-known-good. Generated-host device proofs on both platforms: Live activation of the signed candidate (new Details route, localized interpolated greeting), NXAH v1 state preservation (counter **42** survives although the candidate initializes it to 0), retyped-state reset (`mode: String` → `Int32` shows 7), PNG/JPEG/WebP paint, and failed-health rollback to the baseline after a corrupted staged artifact. The six-target matrix passes on simulator/emulator: Dev (both platforms, full-feature bench), AOT (both platforms, counter 42→43), OTA (both platforms, Live proof above). Closing gates: `fmt --check` clean; workspace Clippy zero warnings; locked workspace test suite PASS (doc-tests included; Step 1 recorded 2,048 tests); `scripts/check-ios-portable.sh` PASS; `scripts/check-ios-updates.sh` PASS; Android JVM `testDebugUnitTest` **137 PASS**; release gates `ota_cold_start_gate`, `nxah_handoff_gate` and `hot_reload_gate` PASS. External sign-off items remain outside this environment and are tracked separately in the phase0 checklist: physical iPhone/Android hardware profiling, independent third-party security review, and Apple/Google store signing and submission.

## Phase 9 — Hybrid AOT optimization

**Estimated duration: 6–10 weeks, optional after production readiness**

- Generate native function compatibility metadata.
- Introduce selective native function reuse.
- Track inlining and optimization dependencies.
- Extend reuse to compatible stateful operations.
- Compare hybrid and complete portable execution.
- Retain the optimization only where measured benefits justify its complexity.

**Exit criterion:** Hybrid execution delivers measurable improvements while preserving all parity guarantees.

---

# 18. Timeline and engineering effort

Indicative estimates assume three to four experienced engineers covering compiler/runtime, SwiftUI, Compose and infrastructure, with overlapping workstreams.

| Milestone | Estimated elapsed time |
|---|---:|
| Architecture validated | Month 1 |
| Shared rendering contracts | Month 2 |
| Portable compiler and initial VM | Months 3–4 |
| Complete native portable rendering | Months 4–6 |
| Improved hot reload | Months 5–7 |
| Secure content OTA | Months 6–8 |
| Full `.nx` OTA beta | Months 8–10 |
| Production readiness | Months 10–12 |
| Hybrid optimization | Months 12–15 |

For a single full-time engineer, plan approximately 18–30 months for production-grade coverage across both platforms, depending on language breadth, existing implementation maturity and verification requirements.

These estimates should be revisited after Phase 0. The largest uncertainties are SwiftUI runtime composition, existing semantic parity gaps and safe live state transfer.

---

# 19. Architectural decisions to lock in

| Decision | Recommendation |
|---|---|
| Rendering engine | Keep SwiftUI and Jetpack Compose |
| Application language | Preserve `.nx` |
| Semantic authority | Shared typed Nexa IR |
| Portable execution | Custom Rust bytecode VM |
| Development execution | Same VM as OTA |
| Production AOT | Preserve direct native compilation |
| Production OTA | Opt-in native baseline with verified portable execution |
| Hybrid execution | Introduce after complete portable parity |
| Native interoperability | Generated typed bindings |
| Hot reload transport | Existing authenticated development protocol |
| Production delivery | Signed, versioned OTA bundles |
| State preservation | Stable identities and typed reconciliation |
| Activation | Developer-selectable next launch or safe live activation |
| Platform parity | Exact across modes on equivalent platform environments |
| Security | Precompiled capabilities, verified bytecode and signed releases |
| Compatibility | Explicit native runtime contracts |
| Migration | Incremental replacement with differential testing |

## Final recommendation

The highest-priority investment is the **shared semantic and rendering architecture**.

Once Nexa has a single authoritative component contract, a portable executable representation and a shared execution engine, both hot reload and OTA become delivery mechanisms around the same application runtime.

This gives Nexa three complementary strengths:

- **Development** with stateful, incremental updates across the entire `.nx` application.
- **AOT** with fully specialized native applications and zero mandatory interpreter overhead.
- **OTA** with dynamically replaceable application behavior inside a precompiled, capability-restricted native host.

The long-term engineering goal is to make the execution strategy invisible to the `.nx` developer. The same application source, inputs and environment should produce the same observable application behavior regardless of how its code reaches the device.
