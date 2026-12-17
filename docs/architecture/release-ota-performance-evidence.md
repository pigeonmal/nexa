# Release OTA performance evidence

Compare Release AOT, Release OTA portable, and Release OTA hybrid from the
same commit, source, resource digest and toolchain. This excludes development
hosts and simulator or emulator timing. The
[report validator](../../tests/release_ota_evidence.py) checks paired evidence
against an independently selected budget; it neither captures nor authenticates
device evidence. No physical-device results are recorded here.

## Build and pairing

- Run the full matrix separately on each physical iPhone and Android phone.
  Record device model and OS build, fixture and installed build digests, signing
  mode, refresh rate, thermal and power state, memory counter, trace tool version,
  and capture time. Compare within the same device and configuration.
- Use optimized AOT without VM/OTA dependencies, plus staging Release OTA hosts
  in portable-only and hybrid modes. Check the observed mode, program generation,
  and native-hit/fallback counters. Use disposable signing keys and a staging
  repository, not a production rollout. Do not attach a debugger, include a dev
  receiver, or change profiling options between builds.
- Use the same seeded `virtual_list` scroll/fling, row selection, detail/back,
  filtering and idle sequence in every mode; run `bouncing-balls-benchmark`
  separately for continuous animation. Verify content, accessibility labels,
  navigation and state before timing. Mark exact trace windows and retain raw
  captures and hashes; do not extend the FPS window with unrelated idle time.
- Balance mode order across at least 10 matched workload rounds. Collect at
  least 50 independent pairs per cold launch, activation and failed-health
  rollback scenario for p95. Measure launch trigger to first meaningful visible
  frame and failed-health decision to first visible restored frame. Record
  validation, install and mount separately from end-to-end activation. Verify
  preserved release/state and test incompatible state reset separately. Compare
  activation and rollback with Release OTA portable only: AOT has no such path.
  If a required endpoint is unobservable, leave the gate incomplete.

## Android

Use a profileable, optimized Release APK on Android 12+ with FrameTimeline.
[`prepare_android_release_profile.py`](../../tests/prepare_android_release_profile.py)
prepares only the isolated AOT fixture. Enable
`android.surfaceflinger.frametimeline`, `linux.ftrace` with scheduler switch/wakeup
and app `gfx`, `view`, `input` events, and `linux.process_stats` with periodic RSS
samples. Allow the last frame to present before closing the trace window.

```sh
python3 tests/android_release_sample.py run.perfetto-trace \
  --sidecar run-window.json --package PACKAGE --layer EXACT_LAYER
```

The sidecar uses Perfetto trace-clock nanoseconds: `workloadStartNs`,
`workloadEndNs`, `steadyStartNs`, `steadyEndNs`, and passes `parityPassed` only
after independent UI/state verification. Each `taps` entry pairs an observed
`inputNs` with the `surfaceFrameToken` of the frame displaying the expected
change. Do not substitute the next arbitrary frame or app render completion:
the converter measures app-frame start to matching SurfaceFlinger presentation.
Dropped frames count toward jank and presented FPS counts unique display frames.
RSS steady/peak values are sampled, not instantaneous guarantees. Use separate
traces for startup, activation and rollback; never reuse a capture hash as a
separate observation.

References: [Perfetto FrameTimeline](https://perfetto.dev/docs/data-sources/frametimeline),
[Perfetto memory counters](https://perfetto.dev/docs/data-sources/memory-counters).

## iOS

Use an optimized, locally provisioned Release build and the same physical phone
and Instruments options for all modes. Use App Launch for startup, Animation
Hitches for presentation, scheduler data for process CPU where available (label
Time Profiler results as sampled), and VM Tracker for physical footprint. Align
trigger, input, UI generation, activation, health and restored-state events with
signposts and a verified presentation event. `onAppear` or a display-link callback
alone does not establish presentation. Keep peak memory over the full relevant
phase, including transition overlap, and steady memory within the marked idle
window. Do not substitute Android RSS for iOS physical footprint.

Retain raw `.trace` files and identify exported tables with
`xcrun xctrace export --input run.trace --toc`; names and schemas vary by Xcode.
If the trace cannot correlate an endpoint to presentation, mark the gate
incomplete instead of estimating it.

References: [Apple responsiveness](https://developer.apple.com/documentation/xcode/improving-app-responsiveness/),
[Apple signposts](https://developer.apple.com/documentation/os/recording-performance-data).

## Validate the paired report

```sh
python3 tests/release_ota_evidence.py captures.json --policy approved-tolerances.json
```

A passing report means the submitted, matched observations met the supplied
policy. Inspect the trace artifacts and independently verify the physical-device,
build-mode and rendered-state declarations before signing off a release.
