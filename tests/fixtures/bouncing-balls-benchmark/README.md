| **Benchmark** | **Native rendering** | **Capture date: 2026-12-02** |

# Bouncing Balls Benchmark Measurements

This fixture records earlier native-circle captures. The iOS Dev measurements below used a circle-specific DevRuntime fast path that has since been removed, so they are not comparable to the current generic `ForEach` renderer. The old AOT capture did not record its Xcode build configuration. Android has DevRuntime diagnostics, while its matching AOT sweep and the scrolling-screen workload remain open.

## Quick Start

```bash
cd examples/bouncing-balls-benchmark
nexa dev --ios
```

Use the benchmark controls to select a count, let the simulation warm up, then collect one-second Dev HUD samples. For release, build and launch the matching AOT app on the same simulator. Keep the simulator model, OS, refresh rate, ball count, speed, and capture duration identical.

## Historical iOS Capture

| Circles | Dev FPS | AOT FPS | Dev p95 ms | AOT p95 ms | Dev CPU % | AOT CPU % | Dev RSS MB | AOT RSS MB |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 100 | 59.67 | 60.00 | 16.67 | 16.67 | 28.91 | 22.58 | 352.15 | 337.69 |
| 500 | 60.00 | 60.00 | 16.67 | 16.67 | 32.40 | 30.75 | 358.11 | 501.94† |
| 1,000 | 60.00 | 60.00 | 16.67 | 16.67 | 37.88 | 42.02 | 360.43 | 502.07† |
| 6,000 | 33.83 | 7.44 | 41.53 | 147.96 | 85.08 | 100.98 | 380.44 | 501.31 |

Captured on an iPhone 18 Pro Max simulator running iOS 27.0 at a 60 Hz refresh rate. The app retained native SwiftUI circle views; neither build used a canvas. CPU is process CPU and can exceed 100% when work spans multiple cores.

† The AOT process was not relaunched after its 6,000-circle run before the 500- and 1,000-circle readings. Those RSS values include retained high-water memory and are not valid per-count comparisons. Relaunch before each count for a clean memory baseline.

The 6,000-circle Dev reading used `NexaDevCircleListProgram`, which bypassed the generic DevRuntime `ForEach` evaluator. That code has been removed. Treat the Dev values in this historical table as invalid for the current renderer. The old AOT value is also not a verified Release result because the capture did not record its Xcode configuration.

## Current iOS AOT Build Verification

The benchmark was freshly generated through Nexa's AOT project pipeline on 2026-12-02. Its generated app contains no DevRuntime sources. Xcode resolves the Release configuration to `SWIFT_OPTIMIZATION_LEVEL = -O`, `SWIFT_COMPILATION_MODE = wholemodule`, `GCC_OPTIMIZATION_LEVEL = s`, and `DEAD_CODE_STRIPPING = YES`. An Xcode 27.2 Release build for the iOS Simulator succeeded with code signing disabled.

The generated `BallField` is a typed SwiftUI `ForEach` over array indices, with six `when` branches that each emit a native `Circle`; it does not use a Canvas. The verified build settings show AOT is optimized. They do not establish that the earlier 7.44 FPS capture used those settings, and the historical Dev result cannot be compared to the current generic renderer. Rerun both builds with the same simulator and capture procedure before drawing an FPS conclusion.

## Android DevRuntime Diagnostic

| Android Dev path at 100 circles | FPS mean | Frame p50 median | Frame p95 median | CPU mean | RSS mean |
|---|---:|---:|---:|---:|---:|
| Current Compose `Spacer` + native circle shape, compiled sync functions and reusable call buffers | 28.40 | 38 ms | 85 ms | 81.52% | 228.02 MB |

Captured on `sdk gphone6` / Android 12 (`emulator-5554`) as two consecutive 12-second runs, with the HUD disabled. The table shows the mean of 20 one-second samples; frame-time percentiles are medians of `dumpsys gfxinfo`'s cumulative values within those runs. The implementation compiles synchronous function statements once and reuses call scratch buffers; small structs also use inline fields. Each ball remains one Compose `Spacer` with `NexaCenteredCircleShape`, matching the AOT primitives. No canvas or embedded Android `View` is used. This is a repeatable current-path diagnostic, not a before/after comparison. A same-device AOT comparison and the 500–6,000-circle sweep are still pending.

Earlier diagnostic paths, retained for context (different capture protocol, not directly comparable):

| Android Dev path at 100 circles | FPS mean | Frame p50 median | Frame p95 median | CPU mean | RSS mean |
|---|---:|---:|---:|---:|---:|
| Generic Dev interpreter | 12.75 | 77 ms | 113 ms | 96.60% | 227.30 MB |
| Intermediate Android `View` specialization (removed) | 17.74 | 31 ms | 93 ms | 36.28% | 227.77 MB |

Those earlier rows used nine one-second samples per run and are not directly comparable with the recent capture. `dumpsys gfxinfo` p50/p95 values are cumulative since reset; reported values are medians of those cumulative readings. Android Dev measurements remain diagnostic rather than an acceptance baseline. The `View` specialization was removed because it diverged from AOT's Compose rendering. A Perfetto trace was captured for the recent path but has not yet been analyzed.

### iOS Simulator Regression Budgets

| Load | Minimum FPS | Maximum p95 | Maximum CPU | Maximum RSS |
|---|---:|---:|---:|---:|
| 100–1,000 circles | 58.5 | 16.67 ms | 40% | 380 MB |
| 6,000 circles | 30 | 50 ms | 90% | 400 MB |

These gates leave a small margin below the measured Dev result and apply only to the same iPhone 18 Pro Max simulator setup. They do not replace the pending Android budgets or a real-device run.

## Allocation Capture

At 6,000 circles, Instruments Allocations recorded these totals during separate 12-second captures:

| Build | Allocated bytes / second | Allocation events / second |
|---|---:|---:|
| Dev | 86.5 MB/s | 386,928 |
| AOT | 162.9 MB/s | 1,099,594 |

The same Instruments template was used for both captures. Instruments adds profiling overhead, so these runs are for allocation throughput only; use the CADisplayLink probe or the Dev HUD for FPS and CPU comparisons. `liveMallocDeltaMbPerSecond` in the probe is net live-heap growth, not allocation throughput.

## Reproducible iOS Probe

`IosFrameProbe.swift` uses a `CADisplayLink` to record per-second FPS, average frame time, p50/p95 frame intervals, process CPU, RSS, and net live-malloc delta. `inject_ios_probe.py` adds the same probe to the generated SwiftUI app root for Dev or AOT. After building and launching the host, retrieve `tmp/nexa-balls-frame-samples.json` from the app's data container. Keep probe-enabled Dev and AOT runs separate from Instruments captures.

The Dev server also reports save-to-present timing for a hot reload: file-event-to-first-frame, compilation duration, patch/module acknowledgement, and delivery-to-first-frame. These timings describe reload latency; they are not per-frame FPS samples.

## Current Coverage

| Workload | iOS | Android |
|---|---|---|
| Bouncing Balls at 100, 500, 1,000, and 6,000 | Captured | 100-circle Dev diagnostic captured; same-device Dev/AOT sweep pending |
| Representative scrolling screen | Pending | Pending |
| Save-to-first-frame latency | Server timing available; percentile report pending | Server timing available; percentile report pending |
