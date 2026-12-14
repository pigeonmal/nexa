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
