# Architecture and performance

Pipeline: `.nx` → parser/AST → semantic compiler → typed IR → SwiftUI or
Compose source (pure AOT), or typed bytecode executed by the portable
verifier/VM on both hosts. Development and OTA share that portable engine;
pure AOT releases contain no VM, dev or update artifacts. See `crates/` for
implementation and
[`architecture/nexa2.0-interfaces.md`](architecture/nexa2.0-interfaces.md)
for the wire contracts.

## Hot reload

The CLI notification coordinator in `commands/dev_watch.rs` owns the 40 ms save window and native host rebuilds. The warm compiler uses notifications to invalidate cached files under the watched project root. Other callers and source files outside that root use filesystem metadata. Development hosts without native widgets or background handlers omit the duplicate generated app body.

The authenticated WebSocket carries JSON control messages and binary
portable frames: NXPF baselines, NXPD deltas, and JSON diagnostics. A delta
names its base and next revisions and patches templates, the constant pool and
functions incrementally. The server retains the last compiled program and
resends the baseline after a reconnect or rejected delta.

Run `bash tests/hot-reload-large-latency.sh <nexa> <ios|android|all> <new-project-dir>`
for the large project, or
`bash tests/hot-reload-portable-full-feature-latency.sh <nexa> <ios|android> <new-project-dir>`
for the full-feature ABI 10 project. Both include the save window and wait for
the runtime's presented-frame signal; results are written to the fixture's
`latency-*.json` files.

## Editor service

`nexa-lsp` is a stdio JSON-RPC server launched by the VS Code extension. For app files in a project, it uses the incremental compiler across the imported source graph for diagnostics; standalone files receive single-document checks. Completions are context-aware and can include custom icon names discovered from project assets. The server provides diagnostics, completion, hover, signature help, document symbols, definition and references, formatting, quick fixes, and full-document semantic tokens. It uses full-document sync.

LSP positions use UTF-16 code units while compiler spans use UTF-8 byte offsets. Convert only at the protocol boundary with `crates/nexa-lsp/src/line_index.rs`. The server and feature implementations live under `crates/nexa-lsp/src/`; editor integration and user settings live under `editors/vscode/`.


## Engine Comparison

| Feature | React Native | Flutter | Capacitor / Ionic | Nexa |
|---|---|---|---|---|
| **Compilation Model** | Interpreted / JIT (Hermes JS engine) | AOT / JIT (Dart VM) | Web View Runtime (Chromium / WebKit) | **Pure Native AOT (`swiftc` & `kotlinc`)** |
| **UI Rendering Engine** | Fabric / ShadowTree bridge | Custom Skia / Impeller canvas | DOM / Web Canvas | **Platform Native (SwiftUI & Jetpack Compose)** |
| **Runtime Model** | JavaScript runtime and native modules | Flutter engine | System WebView | **Native SwiftUI and Jetpack Compose source** |
| **App Size and Startup** | Depends on app and runtime versions | Depends on app and runtime versions | Depends on web assets and WebView | **Measure the generated app and its linked dependencies** |
| **List Virtualization** | Framework-managed lists | Framework-managed lists | DOM virtualization | **Native list implementation selected by Nexa** |
| **Dynamic Reflection / Boxing** | Heavy | Moderate | Heavy | **Zero (Statically typed down to IR)** |

---

## Performance measurements

Run `nexa audit App.nx --target all` to separate dependency resolution, compiler,
and per-target code-generation wall time. The report also includes generated
source bytes. Add `--release-sizes` to measure native iOS and Android build time
and packaged artifact sizes. Timings are reported in microseconds and depend on
the machine and build cache; compare runs on the same environment. Generated
source size and packaged binary size are separate measurements.

Add `--optimization-report` when you need to see constant-fold counts, removed
constant branches and layouts, and declarations pruned from the typed IR. It is
opt-in so normal compilation does not collect report data.

Run the representative app set three times and keep its JSON report with the
commit and machine metadata:

```sh
export CARGO_TARGET_DIR=/tmp/nexa-verification-target
cargo build --release -p nexa-cli
python3 tests/benchmark-suite.py "$CARGO_TARGET_DIR/release/nexa" /tmp/nexa-benchmarks
```

The report records medians and raw samples for `counter`, `todo_app`,
`virtual_list`, and `showcase`. For a runtime reload check, run
`tests/hot-reload-latency.sh <nexa> <ios|android> <project-dir>` on each target.
For UI runtime work, profile the Release `virtual_list` screen while scrolling
with Instruments (Allocations and Time Profiler) and Android Studio's Memory
Profiler; record device, OS, build mode, and the measured frame or allocation
result. Compare measurements only across matching devices and toolchains.

---

## 2. Compilation Pipeline

```mermaid
graph TD
    NX[".nx Source Files"] --> Syntax["nexa-syntax\n(Lexer & Recursive Descent Parser)"]
    Syntax --> AST["Typed Abstract Syntax Tree"]
    
    AST --> Compiler["nexa-compiler\n(Semantic Analysis, Type Inference & Optimization)"]
    Compiler --> IR["Typed Intermediate Representation (nexa-ir)"]
    
    IDL[".nxid Plugin Contracts"] --> PluginIDL["nexa-plugin-idl\n(Grammar & Schema Validator)"]
    PluginIDL --> Codegen["nexa-codegen\n(Swift, Kotlin & C++ Bridge Generator)"]
    
    IR --> SwiftBackend["nexa-backend-swift\n(SwiftUI AOT Generator)"]
    IR --> KotlinBackend["nexa-backend-kotlin\n(Jetpack Compose AOT Generator)"]
    
    Codegen --> SwiftBackend
    Codegen --> KotlinBackend
    
    SwiftBackend --> XcodePlan["Deterministic Host Plan (iOS)"]
    KotlinBackend --> GradlePlan["Deterministic Host Plan (Android)"]
    
    XcodePlan --> Xcode["Xcode Build"]
    GradlePlan --> Gradle["Gradle Build"]
```

### Compiler Phases:
1. **Lexical & Syntactic Analysis (`nexa-syntax`)**:
   - High-throughput tokenizer and recursive descent parser.
   - Emits structured AST with byte-accurate `Span` references for rich compiler diagnostics.
2. **Semantic Verification & Type Inference (`nexa-compiler`)**:
   - Resolves all symbol references across files and plugin schemas.
   - Validates component hierarchy, modifier constraints, and reactive bindings.
   - Eliminates dead code paths and unused variables.
3. **Typed Intermediate Representation (`nexa-ir`)**:
   - Platform-independent representation of layout trees, reactive states, and business logic.
   - Strictly typed: primitives (`Int`, `Double`, `Bool`, `String`), enums, structs, collections, and generic containers (`Result<T, E>`).
   - Folds style expressions for layouts, scroll views, and text through the same pass for AOT and the portable host. Swift skips native modifiers for unit scale and zero offset, rotation, and blur, and skips the compositing wrapper for constant full opacity. Compose keeps the authored layer boundaries for redraw isolation.
   - Retains dynamic effects, explicit arrangement, and marquee ownership. Both backends consume the simplified tree and keep nonidentity styles on their existing native paths.
   - Marks pure Shape dimension reads for native measurement. Compose resolves those reads in layout, and AOT and the portable host share the same measured primitive for explicit shape animations. Dimensions that evaluate calls retain their authored evaluation order.
   - iOS Masonry stores estimated card runs and measured overrides, then creates UIKit layout attributes on demand. AOT emits the masonry layout only when the app reaches that axis.
4. **Native Code Emission (`nexa-backend-swift` & `nexa-backend-kotlin`)**:
   - Emits native Swift (SwiftUI) and Kotlin (Jetpack Compose) source.
   - Enforces zero type erasure and unboxed reactive state containers.
   - iOS AOT and the portable host share an in-flight image loader. Overlapping views of the same URL share one read and reuse a decode that meets their resolution. Height-constrained fit images use the display scale and oriented metadata to size the decode.
   - The iOS loader bounds simultaneous local file reads and decodes. It drops queued requests when their last view leaves and releases active slots after native work exits. AOT emits the loader only for file or remote images.
   - Android AOT binds staged image assets and remote placeholders to drawable resource IDs during generation. The portable host and names supplied by native resources use the same Compose painter through name lookup.
   - Android FastList observes end visibility until delivery for the current item count. The portable host mounts position and end observers only for configured behavior. Both paths use the same typed viewport checks.
   - The Android portable host keys native conditional content by the selected branch. Distinct branches own separate native state, and edits within a branch retain its identity.

---

## Portable execution and OTA

Two execution strategies share one typed IR and one semantic architecture:

| Strategy | Input | Runtime | Shipped artifacts |
|---|---|---|---|
| Pure AOT | SwiftUI / Compose source | OS frameworks only | No VM, dev or update code |
| Portable (Dev, OTA) | `.nxb` typed bytecode | `nexa-vm` through `nexa-runtime-ffi` | Verified program + native host |

- `.nxb` v1 is the portable program: typed bytecode, render templates, state
  schema, constants and resource descriptors. The Rust verifier is
  authoritative; the Swift and Kotlin hosts decode only what they render.
- Development hosts negotiate `program_delta_v1` and receive an NXPF baseline
  followed by NXPD deltas. Each delta is forked, verified and swapped in one
  transaction; a failed mount keeps the last good generation and state.
- OTA bundles (`NXOTA`) carry the program, resources and an Ed25519-signed
  manifest with host compatibility, release sequence, capabilities and
  activation policy. TUF metadata is verified before staging, and
  `InstallStore` keeps exactly three durable positions: baseline,
  last-known-good and candidate.
- Live activation exports NXAH v1 state from the mounted AOT baseline,
  reconciles it against the candidate schema by full `StateIdentity` + type
  fingerprint, seeds the candidate VM before its first render (NXVS), and
  commits through the recovery ledger. Incompatible state, navigation,
  storage or in-flight work defers to the next launch; an unconfirmed health
  attempt rolls back.
- Static resources travel as NXRS frames: PNG/JPEG/WebP images plus
  strings/theme catalogs. The runtime resolves only descriptors of the
  selected artifact.
- The portable ABI is currently 10: class descriptors, optional/object/closure
  constants, sorted/grouped collections, screen return channels and plugin
  adapter registries. The AOT semantic contract remains v1.

The shared C ABI is defined in
[`crates/nexa-runtime-ffi/include/nexa_runtime_ffi.h`](../crates/nexa-runtime-ffi/include/nexa_runtime_ffi.h).
The iOS host lives under `runtime/ios/` and the Android host under
`runtime/android/portable/`.

## 3. Core Architectural Invariants

### 1. Elimination of `AnyView` in SwiftUI
Type erasure in SwiftUI (`AnyView`) destroys view structural identity, invalidates diffing caches, and causes unnecessary view redraws and memory allocations during list scrolling.

Nexa **never emits `AnyView`**. Instead, component hierarchies and containers emit concrete generic specializations:

```swift
// Emitted by Nexa: Preserves concrete structural identity
VStack(alignment: .leading, gap: 12) {
    Text(item.title)
        .font(.headline)
    Text(item.subtitle)
        .font(.subheadline)
}
// NEVER emitted: AnyView(VStack { ... })
```

### 2. Unboxed Reactive State in Jetpack Compose
In Kotlin, generic state wrappers (`mutableStateOf<Int>`) box primitive numbers into heap-allocated `java.lang.Integer` objects, triggering garbage collection pressure during rapid UI updates.

Nexa's Kotlin backend analyzes primitive types and selects unboxed primitive state holders:

```kotlin
// Emitted by Nexa: Primitive unboxed state
val counter = remember { mutableIntStateOf(0) }
val progress = remember { mutableDoubleStateOf(0.0) }
val isEnabled = remember { mutableStateOf(false) }

// NEVER emitted: mutableStateOf<Int>(0)
```

### 3. Zero Reflection or Runtime Boxing
- Dynamic string property lookup (`object["key"]`) and runtime reflection (`Mirror`, `java.lang.reflect`) are strictly forbidden.
- Every signal, state, and plugin method call is validated during compilation and bound statically.

### 4. Direct Zero-Copy C++ JNI/FFI Bridging
Native plugins written in C++ communicate with Swift and Android without intermediate JSON serialization or reflection:
- **iOS**: Direct Objective-C++ / Swift C-interop.
- **Android**: Generated JNI bridge passing direct memory buffer views (`uint8_t*`, `size_t`) avoiding unnecessary buffer copies.

---

## 4. Deterministic Host Project Planning

Nexa splits native project generation into five decoupled stages to enable isolated testing without disk I/O:

```mermaid
graph LR
    IR["Typed IR"] --> Units["Source Units\n(nexa-codegen)"]
    Pkgs["Plugin Packages"] --> Prepare["Prepare\n(Artifact discovery)"]
    Units --> Plan["ProjectPlan\n(Pure In-Memory)"]
    Prepare --> Plan
    Plan --> Validate["Plan Validation\n(Collision & Path check)"]
    Validate --> Write["Content-Addressed Write\n(SHA-256 Hashed)"]
```

| Stage | Responsibility | I/O Operation |
|---|---|---|
| **1. Units** | Generates source code compile units with module imports and package declarations | Pure computation (In-memory) |
| **2. Prepare** | Discovers plugin `.nxid` contracts, staging frameworks, and asset directories | Read-only filesystem discovery |
| **3. Plan** | Builds complete virtual tree of Xcode projects, Gradle files, and source trees | Pure computation (In-memory) |
| **4. Validate** | Checks for colliding file names, illegal path traversals, or duplicate modules | Pure computation (In-memory) |
| **5. Write** | Writes files whose SHA-256 content hash changed, preserving timestamps for unmodified files | Content-addressed writes |

> [!NOTE]
> Preserving timestamps on unmodified files prevents Xcode and Gradle from discarding their incremental compilation caches, cutting subsequent build times to sub-second durations.

---

## 5. AOT Code Generation Comparison

### Nexa Source (`.nx`)
```nexa
component CounterCard(title: String, initialCount: Int32) {
    state count: Int32 = initialCount

    Column(gap: 8, padding: 16, background: "#F1F5F9", cornerRadius: 12) {
        Text(title, fontSize: 18, fontWeight: Bold)
        Text("Count: \(count)", fontSize: 14)
        Button("Increment") {
            count = count + 1
        }
    }
}

app ArchitectureExample {
    CounterCard(title: "Reading progress", initialCount: 3)
}
```

The native code below is a simplified shape of the output. Generated names and helper types are compiler-owned implementation details.

### Generated Swift (SwiftUI)
```swift
import SwiftUI

public struct CounterCard: View {
    public let title: String
    public let initialCount: Int
    @State private var count: Int

    public init(title: String, initialCount: Int = 0) {
        self.title = title
        self.initialCount = initialCount
        self._count = State(initialValue: initialCount)
    }

    public var body: some View {
        VStack(gap: 8) {
            Text(title)
                .font(.system(size: 18, weight: .bold))
            Text("Count: \(count)")
                .font(.system(size: 14))
            Button(action: {
                count += 1
            }) {
                Text("Increment")
            }
        }
        .padding(16)
        .background(Color(.secondarySystemBackground))
        .cornerRadius(12)
    }
}
```

### Generated Kotlin (Jetpack Compose)
```kotlin
package com.example.app.ui

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
fun CounterCard(
    title: String,
    initialCount: Int = 0,
    modifier: Modifier = Modifier
) {
    var count by remember { mutableIntStateOf(initialCount) }

    Card(modifier = modifier.padding(16.dp)) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Text(text = title, fontSize = 18.sp, fontWeight = FontWeight.Bold)
            Text(text = "Count: $count", fontSize = 14.sp)
            Button(onClick = { count += 1 }) {
                Text("Increment")
            }
        }
    }
}
```

---

## 6. Incremental Cache Invalidation

The Nexa compiler fingerprints the source graph and native compiler version to safely reuse build outputs. The cache is invalidated if any of the following triggers change:

| Trigger | Description | Invalidation Scope |
|---|---|---|
| **Source Hash** | SHA-256 hash of `.nx` source files and configuration | Changed file & dependent modules |
| **Plugin Contract** | SHA-256 hash of any referenced `.nxid` native contract | Native plugin bridge & host project |
| **Asset Checksum** | Image or asset catalog file modification | Asset catalog resource bundle |
| **Generator Schema** | Internal IR format or backend emission version change | Full workspace rebuild |
