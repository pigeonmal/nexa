# Nexa runtime and release engineering

The [roadmap](../status.md) tracks feature scope. This reference maps runtime
invariants and how to diagnose them. Historical observations do not certify
the current checkout.

## Pick the shortest useful diagnostic

| Question | Tool in this project | What it tells you |
| --- | --- | --- |
| Is the native toolchain ready? | `nexa doctor` | Toolchain, SDK and configured plugin checks without fetching packages. Not a build. |
| Where did this app fail to compile? | `nexa check --json` from the app root | Machine-readable app diagnostics. Use `--ios` or `--android` to narrow the target. |
| Did the optimizer or code generator change the output? | `nexa audit <source.nx> --target all --optimization-report --out <report.json>` | Compiler/backend output and optimizer decisions, not runtime FPS or CPU. Add `--release-sizes` only when intentionally building local unsigned AOT outputs. |
| Does the bytecode runtime work through Android's JNI boundary? | `scripts/check-android-portable-jni-linux.sh` | JVM/JNI integration on Linux, not Android ART or device performance. Use the native host and device checks below for those. |

Start with the exact source revision, target and execution mode when recording
a result. Use [the repository check matrix](../../AGENTS.md#verification) for
workspace changes.

## Where to start

| You are changing… | Inspect first | What can go wrong |
| --- | --- | --- |
| Language or generated code | `crates/nexa-compiler/src/{portable.rs,optimize.rs}`, then `crates/nexa-backend-{swift,kotlin}` | AOT and OTA can accept the same syntax but differ in behavior; check both. |
| Bytecode, VM or hybrid execution | `crates/nexa-program/src/native_compatibility.rs`, `crates/nexa-vm/src/{lib.rs,native.rs,snapshot.rs}`, `crates/nexa-runtime-ffi/build.rs` | On any mismatch, execute bytecode. Match transitive fingerprints, budgets, values and state, not just return types. |
| Hot reload or forked deltas | `crates/nexa-dev-protocol`, `crates/nexa-dev-server`, and `crates/nexa-runtime-ffi/src/lib.rs` | Applied, mounted, and actually visible are different events. Never give failed or stale candidates the current generation. |
| OTA activation or recovery | `crates/nexa-updates/src/{install_store.rs,recovery.rs}`, FFI `ota_store_ffi`, then both generated app roots | Version, artifact, health attempt, runtime and UI mount owner must agree. Distinguish stale callbacks, cancellation and confirmed failure. |
| Images and other resources | `crates/nexa-cli/src/{ota.rs,project.rs}`, portable host resource loaders | Resolve packaged resources through the active verified artifact, and preserve the matching state, renderer and resources when reverting. |
| Lists, animation, or screen behavior | `runtime/ios/portable/NexaPortableNodeHost.swift` and its Android counterpart | Match behavior before comparing speed. List IDs, row actions, animation duration and first presented content are observable. |
| App size, builds, or troubleshooting | `crates/nexa-cli/src/{commands.rs,project.rs,audit/native.rs}`, `scripts/verify-release-artifacts.py` | Keep AOT isolation and signed post-package gates. Unsigned local audit sizes are not device or store-delivered sizes. |

## Phase checkpoints

The original roadmap groups phases 1–4. The rows below do not invent separate
historical phase titles. No test result on an earlier revision certifies the
cumulative candidate.

| Phase | Current assessment |
| --- | --- |
| 0 | Shared interfaces and divergence baselines exist. Use the same app, inputs and controls when rerunning comparisons. |
| 1–4 | Typed compiler, bytecode, VM, verifier, FFI and native hosts exist. Whole-language OTA/AOT parity is not established; route arguments and animation semantics are examples. |
| 5 | `ProgramDelta` hot reload and rendering probes exist. Recorded simulator/emulator timings predate this audit candidate. |
| 6 | Signed bundles, TUF, recovery and resources exist. Retest exact resource bytes, last-known-good after interruption, and migration refusal. |
| 7 | Live OTA exists for a portable subset and a constrained activation path. Second successive Live activation, complete signed source graphs and candidate-scoped first-mount recovery remain open. |
| 8 | Historical automated/simulator/emulator checks are recorded, not current full qualification. Physical hardware and independent security/signing gates remain open. |
| 9 | Experimental native reuse, off by default. Metadata and exact fallback are present. General inlining/optimizer dependency tracking and native state mutation are not enabled. Stateful VM functions may call pure native helpers; async execution stays portable. Physical paired comparison and measured-benefit exit criteria are open. |

### Phase 9 verification steps

1. Read the six original requirements in `git show 9edb855:docs/status.md`
   under “Phase 9 (optional) scope.” Compare them against
   [the experiment](../status.md#phase-9-experiment).
2. On the final, pinned revision, run the focused program fingerprints, VM
   native dispatch, native parity, and both generated-host fixture runs in
   [status](../status.md#phase-9-experiment). Demonstrate baseline-native,
   changed-portable, restored-native on the same logical operation.
3. Check budget fallback, wrong return shape, caught unwind, signed integer
   edges, transaction rollback, async suspension and rebind. A trusted helper
   returning a same-typed wrong value needs differential tests; shape checks
   alone cannot detect it. Do not treat process faults as recoverable unwinds.
4. Keep hybrid off by default until the same signed fixtures show safe, material
   benefit on real devices, including actual native-use and fallback evidence.
   Historical Linux synthetic timings are not mobile Release timings.

## Next patches and acceptance gates

- Qualify fork-vs-in-place derived state on a constant-only NXPD delta.
  Forked candidates now try a bounded extension-9 recompute on private state.
  A blocked effect, unexpected write, or missed terminal store discards the
  batch. Legacy metadata does not independently certify derived destinations.
  Check the first candidate frame and that the old runtime state is unchanged.
  Signed Release NXVS state import is separate: the seed can still overwrite
  derived values. Bind a seeded refresh to the exact artifact and certify its
  destinations before widening Live activation.
- Inventory animation parity against native output. Android portable can ignore
  content-size animation; iOS portable also has gaps around NumberFlow, Marquee
  and TextReveal. Do not equate an omitted animation with faster rendering.
- Complete candidate-scoped mount recovery on both hosts before enabling any
  wider Live path. On uncertain persistence, stop and reopen; never blindly
  mark whichever slot happens to be active as failed. Use separate observations
  for UI installed, exact first presented content, and health persisted.
- Complete signed project graph input using bounded, explicitly supplied
  sources and resources. Keep source resolution separate from signer code,
  prohibit unreviewed host/plugin effects, and store exact inputs for replay.
- Qualify heavy Release workloads: long/sectioned lists, dynamic style and
  image rows, repeated animation, and compute/state updates plus rapid input.
  Compare render and interaction parity first. Measure visible first frame,
  input-to-frame latency, p95/p99 frame times, jank/FPS, CPU and peak/steady
  process memory. Measure archive/compressed content, delivered and installed
  bytes separately with the same app and platform settings.
- Run `make verify`, `make check`, `make test-full`, then `make ios` and
  `make android` on qualified hosts. The Linux JNI harness does not run ART.
  Follow [the physical-device evidence guide](release-ota-performance-evidence.md)
  and [the release checklist](../release-checklist.md). Use one pinned source
  revision, AOT/OTA-portable/OTA-hybrid builds, explicit artifact hashes,
  matching screen markers, and original traces. No promotion on missing or
  inconclusive evidence.

Record the exact revision and device/toolchain with each result. A patch
applying cleanly does not establish a successful build or release.
