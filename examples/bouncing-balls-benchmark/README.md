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

For a native performance result, measure an AOT release build with `nexa release --all`. `nexa dev` renders through the interpreted DevRuntime, so its FPS also includes hot-reload overhead. Press `p` in the `nexa dev` terminal to show live FPS and frame time while developing.
