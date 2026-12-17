---
name: nexa-performance
description: "Use when analyzing, profiling, or optimizing Nexa runtime performance, memory allocations, binary sizes, SwiftUI/Compose layout trees, or C++ JNI/bridging overhead."
---

# Nexa Performance

Find real costs with evidence. Do not report a speedup that was never measured.

## Invariants that must hold

| Invariant | Why |
|---|---|
| Avoid `AnyView` in generated SwiftUI hot paths and virtualized list cells | Type erasure can obscure view identity and add allocation or update costs. Preserve the specialized generic content slots; profile the affected path rather than assigning a fixed cost to type erasure. |
| No boxed primitive state in Kotlin | `mutableStateOf(0.0)` allocates `MutableState<java.lang.Double>` and boxes on every mutation. Use `mutableIntStateOf`, `mutableLongStateOf`, `mutableDoubleStateOf`. |
| No reflection, string member lookup, or untyped containers | These defeat AOT entirely. |
| `FastList` work proportional to visible rows | Eagerly materializing the full collection or rebuilding on every scroll frame is the defect. |
| Feature-gated native output | A capability absent from optimized IR must not add a dependency, import, or runtime helper to the app. |

## What counts as evidence

Ranked by strength:

1. **Measured on a target build** — allocations, retained objects, recomposition counts, CPU time,
   frame timing, binary size.
2. **Compiler output** — `nexa audit` reachability and generated-dependency reports; generated
   source volume per feature.
3. **Source inspection** — establishes that a pattern *exists*, never that it is slow.

Never infer a speedup from fewer source lines or from native-looking syntax. When you report a
finding, state which of these three produced it.

## Workflow

1. **Locate the output.** `nexa audit App.nx --target ios|android` for capability reachability, or
   read the generated units under the build directory. Record whether the artifact is pure AOT,
   portable development, Release OTA portable, or Release OTA hybrid. A debug or simulator
   measurement cannot stand in for a Release OTA measurement.
2. **Find the hot path.** Name the specific construct: which `.nx` source, which generated
   function, which Compose recomposition scope.
3. **Measure it.** iOS: Instruments *Allocations* and *Time Profiler* while scrolling.
   Android: Android Studio *Memory Profiler* and *Layout Inspector* for recomposition counts.
4. **Fix and re-measure.** A fix without a second measurement is a proposal, not a result.

### Build isolation and runtime measurements

- Shared native primitives do not make pure AOT execute bytecode. Inspect the optimized pure AOT
  artifact for accidental VM, dev, or update dependencies. Do not estimate shipped overhead from
  source size: Swift dead stripping and Android R8/resource shrinking can remove unused helpers.
- For reload latency, use a real source edit on a running simulator/emulator and verify the changed
  value is presented. Record save-to-frame latency separately from watcher, compile/publish, and
  native apply. Use the [hot-reload harnesses](../../../docs/architecture.md#hot-reload); the
  [roadmap](../../../docs/status.md#measured-gates-phase-8-baseline) records historical results,
  not performance guarantees for a new build.
- Compare AOT and portable dev host screenshots and accessibility trees on the same platform using
  [`tests/hot-reload-aot-parity.sh`](../../../tests/hot-reload-aot-parity.sh). Include interaction
  flows; screenshot similarity alone misses wrong actions, accessibility semantics, and frames.
- For a Release OTA or hybrid claim, follow the [physical-device capture procedure](../../../docs/architecture/release-ota-performance-evidence.md).
  Check behavior and actual execution mode before comparing times. A host build, synthetic VM
  microbenchmark, or structurally valid report is not physical-device evidence.

### Asset-catalog size

- Report the executable, app bundle, APK/AAB, and embedded assets separately. A large `.app` bundle
  may be dominated by `Assets.car`, not generated UI code. On macOS, inspect it with
  `assetutil --info <path-to-Assets.car>` and group `SizeOnDisk` by asset type and name.
- Alternate icon renditions can dominate an asset catalog. Measure them in the actual artifact
  before attributing bundle size to the runtime or predicting savings.

## Platform-specific traps

**SwiftUI.** `AnyView` around section headers, sticky headers, or rows destroys view identity
across layout passes. User enums inside `Result` must conform to `Error`; generated ones are
`String, Error`-backed so a case name crosses the boundary without runtime type information.

**Compose.** Reading `LazyListState.layoutInfo` inside `snapshotFlow` without filtering emits on
every sub-pixel offset change, allocating `LazyListItemInfo` lists and churning the GC — append
`.distinctUntilChanged()`. Modifier order is behavior, not taste: transforms, clipping, padding,
backgrounds, and hit targets change drawing and input semantics. Use `derivedStateOf` only when it
removes meaningful downstream recomposition, not as a wrapper around every read.

**C++ / JNI.** Tie native handle release to its owning app, screen, or component. Call
`close()` or `dispose()` where the generated contract provides it; do not rely on finalization
for resource cleanup. Use the generated ownership annotations and compare both native paths.

## Reporting

For each finding: the `.nx` construct that triggers it, the generated consequence, the measured or
inspected cost, and a focused correction. State which paths you inspected and which you could not
verify.
