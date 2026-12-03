| **Nexa example** | **iOS: SwiftUI · Android: Jetpack Compose** | **Rendering: native views** |

`Bouncing Balls Benchmark` mounts one native circle view for every ball and animates the collection with one shared frame task. The screen fills the device with no framed arena, and the ball count has no application-level cap.

## Quick start

```bash
cd examples/bouncing-balls-benchmark
nexa check
nexa dev
```

## Benchmark controls

- Pause or resume the shared simulation.
- Add or remove 50 or 100 balls with each tap. Removal stops at zero; addition has no fixed ceiling.
- Select a shared speed multiplier: 0.75×, 1×, or 1.5×.
- Balls bounce off the device edges. Ball-to-ball collisions are disabled.

## Native rendering

`BallField` expands the typed ball array directly into native `Circle` shapes, one per ball. It avoids an extra component call, per-ball row, or transparent spacer. SwiftUI owns each iOS view and Jetpack Compose owns each Android composable. The parent advances all ball positions in one 16 ms task, avoiding a separate timer and state store per ball. No GPU canvas is used.

For a native performance result, measure an AOT release build with `nexa release --all`. `nexa dev` renders through the DevRuntime, so record it separately from AOT. Press `p` in the `nexa dev` terminal to show one-second samples of FPS, average frame time, frame-time p50/p95, CPU, and memory. iOS reports process RSS and live malloc-size delta; Android reports process CPU, PSS, and UI-thread allocated bytes per second. These platform memory figures use different definitions, so compare each platform against its own AOT capture.

For live Android metrics outside the HUD, run `python3 watch_android_fps.py --device <adb-serial> --mode dev --ball-count 1000 --duration 30 --output /tmp/balls-dev-1000.json`. It records rendered FPS, gfxinfo frame-time p50/p95, process CPU, Linux RSS, and DevRuntime UI-thread allocations when the `p` overlay is enabled. It does not inject a drawing surface into the benchmark. Use Instruments Allocations/Time Profiler on iOS and Android Studio Profiler or Perfetto on Android when measuring whole-process allocation churn; the HUD's allocation fields are lightweight in-process indicators, not substitutes for allocator traces. Keep the device, ball count, build type, refresh rate, and capture duration identical when comparing Dev and AOT.

See [the measurement fixture](../../tests/fixtures/bouncing-balls-benchmark/README.md) for the iOS Dev/AOT baseline, regression budgets, allocation capture, and remaining cross-platform benchmark coverage.
