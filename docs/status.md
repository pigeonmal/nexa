# Nexa 2.0 status

Updated: 2026-12-16.

## Roadmap

| Phase | Status | Scope |
|---|---|---|
| 0 — Baselines and feasibility | Complete | Shared interfaces, divergence audits, platform feasibility |
| 1–4 — Portable compiler, VM and native rendering | Complete | Typed bytecode, verifier/VM, shared Swift/Kotlin primitives |
| 5 — Hot reload | Complete / Validated | `ProgramDelta`, portable dev hosts, state-preserving deltas |
| 6 — OTA foundation | Complete / Validated | Signed bundles, TUF, `InstallStore`, recovery, resource catalogs |
| 7 — Live OTA | Complete / Validated for the portable subset | Live handoff (NXAH), seeded mount and staged rollout; generated hosts accept same-schema storage only |
| 8 — Production hardening | Complete / Validated | ABI 10, six-target matrix, sub-100 ms reload, device Live proofs |
| 9 — Hybrid AOT optimization | Experimental; off by default | Host-built native helpers with automatic portable fallback; mobile evidence pending |

Phase 8 was closed for the automated, simulator and emulator scope. External
sign-off still requires physical iPhone and Android hardware profiling, an
independent third-party security review, and Apple App Store / Google Play
signing and submission. Those items are tracked in
[`release-checklist.md`](release-checklist.md).

## Measured gates (Phase 8 baseline)

Release host gates (median, budget): OTA cold start **9.2 ms** (< 15 ms),
NXAH handoff **0.5 ms** direct Rust / **0.8 ms** through FFI (< 16 ms), warm
edit cycle **0.15 ms** (< 100 ms).

Full-feature 50-sample warm reload on device hosts (5 warmup + 50 measured
edits per case, `program_delta_v1`, zero portable fallback, 165/165 presented
deltas):

| Platform | Text | Property | Function |
|---|---:|---:|---:|
| iOS Simulator | 88.2 ms p95 | 92.7 ms p95 | 81.4 ms p95 |
| Android Emulator | 85.5 ms p95 | 85.5 ms p95 | 85.5 ms p95 |

The six-target matrix (iOS/Android × Dev/AOT/OTA) passes on simulator and
emulator. Generated-host Live OTA was verified with NXAH state preservation,
retyped-state reset, PNG/JPEG/WebP rendering, and failed-health rollback.

## Phase 9 experiment

Hybrid execution is opt-in at **host build time**. Set
`NEXA_NATIVE_BASELINE=/absolute/path/to/trusted-baseline.nxb` for the Cargo build
of `nexa-runtime-ffi`. With the variable unset, the archive has no generated
helper registry. The generator compiles up to 64 eligible straight-line `Int32`
helpers: constants, register copies, wrapping addition/subtraction/multiplication,
and a final value return. It does not generate native state mutations or helper
calls. Portable stateful handlers can invoke these pure helpers. If the verified
function no longer matches the host fingerprint, the VM runs the portable body.
The host baseline is a trusted build input, not a way to load executable code
from an OTA bundle.

Run the portable/native host-fixture checks from the workspace:

```sh
python3 scripts/cargo-safe.py test --locked -p nexa-runtime-ffi --lib generated_native_host -- --nocapture
fixture="$(find "$PWD/target/debug/build" -name native_fixture.nxb -print -quit)"
test -n "$fixture"
scratch="$(mktemp -d)"
cp "$fixture" "$scratch/native_fixture.nxb"
NEXA_NATIVE_BASELINE="$scratch/native_fixture.nxb" NEXA_TEST_REQUIRE_NATIVE_FIXTURE=1 \
  python3 scripts/cargo-safe.py test --locked -p nexa-runtime-ffi --lib generated_native_host -- --nocapture
```

The second run requires native execution before a baseline-compatible helper
changes, portable fallback after the change, and native reuse after the original
body is restored, with matching state across reloads. For the informational
Linux VM microbenchmark:

```sh
python3 scripts/cargo-safe.py test --locked --release -p nexa-vm --test native_parity \
  hybrid_vs_portable_stateful_timing -- --ignored --nocapture
```

It compares the same fixture with and without a registered Rust helper and
reports p50/p95 of batch-mean nanoseconds per call after checking output and
state equality. It is not a measurement of generated mobile helpers, save-to-frame
latency, or OTA activation. Keep the optimization experimental until paired
mobile runs show a useful improvement without parity or recovery regressions.
The Phase 8 figures above do not validate Phase 9 or replace the physical iOS and
Android checks in the [release checklist](release-checklist.md).
For the phase matrix and verification order, see [runtime and release engineering](architecture/nexa2.0-runtime-and-release.md).

### Portable OTA boundaries

OTA bundles still use the portable `.nx` subset. The ABI 13 candidate adds one
passive `NavigationLink` label tree (`Text`, `Image`, `Row`, `Column`, or `Stack`)
for a standard card link with no destination arguments. Plain text keeps its
older wire path. The candidate has not been validated on physical devices;
existing plain-text link payloads may encode destination arguments, but the
portable hosts do not deliver those arguments to the destination. `nexa ota
build` rejects argument-carrying links before signing, for both source and
imported `.nxb`; this does not change AOT builds or old payloads.

Shared-element and shared-container navigation, custom navigation transitions,
and plugin object constructors and instance methods remain unsupported on the
portable path. Changes to plugin contracts, permissions, native assets, and
OS-scheduled background handlers require a rebuilt host. Successful AOT
generation does not prove OTA parity.

## Where to read more

- Runtime and compiler design: [`architecture.md`](architecture.md)
- Portable wire formats and ABI: [`architecture/nexa2.0-interfaces.md`](architecture/nexa2.0-interfaces.md)
- Language and components: [`language-guide.md`](language-guide.md), [`components/README.md`](components/README.md)
- Release process: [`release-checklist.md`](release-checklist.md)
