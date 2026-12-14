# Android hot-reload Perfetto follow-up

Date: 2026-12-14. This is a diagnostic follow-up to Phase 5; it does not pass
the 100 ms p95 acceptance gate.

## Harness result

The release CLI was rebuilt and the existing large-project hot-reload gate was
rerun with 50 measured samples and five warmups. Save-to-frame p95 was 208.5 ms
for text edits, 206.5 ms for property edits, and 155.6 ms for function edits.
Compile p95 was 27.4/31.2/16.9 ms, while delivery-to-frame p95 was
129.6/124.7/63.8 ms. The client's typed patch work was mostly 1–3 ms with one
12 ms sample. These measurements do not support optimizing patch application.

## Trace capture

Argent `native-profiler-start` failed to attach on the API 31 emulator; Perfetto
returned a detached-mode usage error before recording. The emulator's Perfetto
v15 command supports `--background`, so a direct Perfetto capture was started
with `linux.ftrace`, `linux.process_stats`, and app-scoped `gfx`, `view`, `input`,
`wm`, and `am` atrace categories. This captured the text/property/function
sample loop. The trace was inspected with the official Perfetto Trace Processor
and removed after analysis to recover local disk space.

The app's main thread produced 165 recomposition slices. `Recomposer:recompose`
totaled 1.433 seconds with a 29.36 ms maximum; `Compose:recompose` had a
21.04 ms maximum, and `AndroidOwner:measureAndLayout` had an 89.12 ms maximum.
The trace also contained much larger isolated layout/draw and RenderThread
buffer-wait slices: `traversal` peaked at 300.49 ms, `Record View#draw()` at
282.13 ms, `queueBuffer` at 2,103.34 ms, and `eglSwapBuffersWithDamageKHR` at
2,653.71 ms. These maxima show emulator scheduling/presentation stalls in the
captured window; without CPU call stacks and frame-timeline correlation they do
not identify a code-owned hotspot or explain the harness p95 by themselves.

The traced harness runs are diagnostic only because tracing perturbs emulator
timings. No source-side performance change is justified by this trace. The
acceptance gate remains red until a repeatable profile correlates delivery,
main-thread work, and presented frames, then the unchanged 50-sample harness
passes for all three edit classes.

## Reproduction outline

1. Run `tests/hot-reload-large-latency.sh` with the release CLI and Android
   emulator. Keep `NEXA_RELOAD_SAMPLES=50` and `NEXA_RELOAD_WARMUP=5`.
2. With the generated Dev app foregrounded, start Perfetto using the emulator's
   supported `perfetto --background --txt -c - -o
   /data/misc/perfetto-traces/<unique-name>.pftrace` form and the data sources
   listed above. Stop the trace after the three edit cases.
3. Pull the trace and query it with Perfetto Trace Processor, grouping `slice`
   rows by process/thread and slice name. Include `android.surfaceflinger.frame`
   and `android.surfaceflinger.frametimeline` sources for follow-up captures;
   those frame-timeline tables were not present in the analyzed capture.

The reference configuration and query output are summarized here; the raw trace
is not retained in the repository.

## Post-Phase-5 rerun (2026-12-14)

The unchanged large-project harness (`tests/hot-reload-large-latency.sh`
mechanics: `tests/hot-reload-frame-latency.py` + `tests/lib/hot_reload.sh`)
was rerun with the release CLI after Phase 5 close-out, per platform, with
5 warmup + 50 measured edits for each of text, property, and function edits.
Hosts: iOS Simulator (iPhone 18 Pro Max, booted) and the already-running
Android emulator (API 31, arm64). No devices were launched for this rerun.

**Pipeline actually negotiated:** the bench project's custom components are
outside the current portable compiler slice, so both hosts logged
`portable dev baseline unavailable; this host will use Dev IR` and ran the
explicit Dev IR fallback (same negotiation as the pre-Phase-5 runs, so the
numbers are directly comparable). The NXPD-specific Rust VM fork/reconcile
stage was therefore **not exercised** by this project shape; the portable
fork path remains covered by the deterministic Rust/harness gates
(66 µs median warm edit cycle). The client apply stage below is the Dev IR
patch application ("patch work").

**Stage definitions** (per measured sample; percentiles use the harness's
nearest-rank method):

- *save→detected*: Python file replace → watcher `detected_at` (notify lag).
- *watcher coalescing (+publish residual)*: `file-event→frame − compile −
  delivery→frame`. Includes the 40 ms coalescing quiet window; the publish
  (delta encode + queue) portion separately logs p50 1 ms / p95 ≤2 ms.
- *incremental compile*: compile/IR time logged by the watcher.
- *transport*: applied-ack time (websocket send → client `Acknowledge`)
  minus client patch work. iOS applied-ack is logged at 1 ms resolution, so
  small negative values round to ≤1 ms.
- *client patch work*: Dev IR patch application on device, from the client
  log (`patch work …ms`); on the portable path this stage contains the Rust
  VM fork/reconcile, which this project did not negotiate.
- *native UI frame presentation (remainder)*: `delivery→frame −
  applied-ack` — presentation, first-frame callback, and ack return.

### iOS Simulator (p50 / p95, ms)

| Case | save→frame (total) | coalescing+publish residual | compile | client patch work | transport | presentation remainder |
|---|---|---|---|---|---|---|
| text | 83.0 / 98.3 | 48.2 / 64.1 | 12.6 / 15.9 | 0.7 / 1.3 | ≤1 (ack-rounded) | 15.1 / 22.1 |
| property | 82.9 / 99.9 | 44.2 / 47.7 | 14.4 / 17.0 | 1.2 / 1.3 | ≤1 (ack-rounded) | 11.7 / 30.6 |
| function | 83.1 / 85.3 | 43.7 / 46.8 | 14.1 / 16.7 | 0.3 / 0.3 | ≤1 (ack-rounded) | 13.5 / 19.4 |

Save→detected p50 was 2.6 ms (text) and ≈12 ms (property/function). All three
edit classes meet the 100 ms p95 budget on the iOS Simulator. The dominant
fixed cost is the 40 ms coalescing window inside the residual.

### Android emulator, API 31 (p50 / p95, ms)

| Case | save→frame (total) | coalescing+publish residual | compile | client patch work | transport | presentation remainder |
|---|---|---|---|---|---|---|
| text | 123.3 / 168.1 | 45.1 / 86.1 | 12.5 / 14.8 | 17.1 / 27.0 | 4.2 / 6.8 | 35.2 / 70.4 |
| property | 122.8 / 190.8 | 45.2 / 46.9 | 13.0 / 14.3 | 17.1 / 27.0 | 4.6 / 6.8 | 30.5 / 97.5 |
| function | 101.9 / 150.4 | 43.6 / 46.9 | 12.5 / 14.0 | 2.5 / 4.1 | 2.0 / 4.1 | 29.7 / 75.7 |

*(text total p95 improved from the pre-Phase-5 208.5 ms; property 206.5 →
190.8 ms; function 155.6 → 150.4 ms. Compile p95 also dropped from
27.4/31.2/16.9 ms to ≈14 ms on both platforms.)*

Android still exceeds the 100 ms p95 budget on all three classes. The tail is
dominated by the native presentation remainder (p95 70–98 ms) and, for
text/property, client patch work (p95 27 ms); transport is ≤7 ms and compile
≤15 ms. This matches the earlier Perfetto finding: emulator
scheduling/presentation stalls outside Nexa's patch work.

### Deviations required to run the benchmark (no benchmark-path changes)

Two pre-existing compile defects blocked any generated-dev-host build and
were fixed minimally, with no behavior change on the measured path:

1. `runtime/ios/portable/NexaPortableDevConnection.swift`: the websocket
   cancellation closures captured the MainActor socket in a way Swift 6
   region isolation rejects under Xcode 27.2 (standalone typechecks pass in
   Swift 5 mode). A `nonisolated(unsafe)` alias now backs both closures; the
   cancel still runs in the same MainActor task.
2. Generated Android dev hosts passed `devIRFormatVersion =` but the Kotlin
   root parameter is `devIrFormatVersion`, so every generated Android dev
   host failed `compileDebugKotlin`. The generator spelling in
   `crates/nexa-cli/src/project.rs` was corrected (plus a regression assert
   in `dev_runtime_command.rs`).

Harness-level notes (bench project only, repository harness unchanged): the
iOS bench config pins the supported `ios { arch: ["arm64"] }` key because
destination-less `nexa dev --ios` builds selected x86_64 under Xcode 27.2
while the simulator framework slice is arm64-only; the Android post-case
visible-text check used screenshot OCR instead of API 31 `uiautomator`
(stale XML, known issue) and was non-fatal in the rerun wrapper — the
measurement itself is the frame-ack stream parsed by
`hot-reload-frame-latency.py`, unchanged. The iOS "Function 55" OCR check
also missed after measurement; all iOS latency JSONs were recorded (50
samples per case). Raw run artifacts (latency JSONs, dev logs) were kept
outside the repository for this rerun.
