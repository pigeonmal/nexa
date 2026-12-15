# Nexa 2.0 status

Updated: 2026-12-15.

## Roadmap

| Phase | Status | Scope |
|---|---|---|
| 0 — Baselines and feasibility | Complete | Shared interfaces, divergence audits, platform feasibility |
| 1–4 — Portable compiler, VM and native rendering | Complete | Typed bytecode, verifier/VM, shared Swift/Kotlin primitives |
| 5 — Hot reload | Complete / Validated | `ProgramDelta`, portable dev hosts, state-preserving deltas |
| 6 — OTA foundation | Complete / Validated | Signed bundles, TUF, `InstallStore`, recovery, resource catalogs |
| 7 — Full `.nx` OTA | Complete / Validated | Live handoff (NXAH), seeded mount, rollout and storage migration |
| 8 — Production hardening | Complete / Validated | ABI 10, six-target matrix, sub-100 ms reload, device Live proofs |
| 9 — Hybrid AOT optimization | Optional / not started | Selective native reuse once measured benefits justify it |

Phase 8 was closed for the automated, simulator and emulator scope. External
sign-off still requires physical iPhone and Android hardware profiling, an
independent third-party security review, and Apple App Store / Google Play
signing and submission. Those items are tracked in
[`release-checklist.md`](release-checklist.md).

## Measured gates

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

## Phase 9 (optional) scope

- Generate native function compatibility metadata.
- Introduce selective native function reuse.
- Track inlining and optimization dependencies.
- Extend reuse to compatible stateful operations.
- Compare hybrid and complete portable execution.
- Retain the optimization only where measured benefits justify its complexity.

Exit criterion: hybrid execution delivers measurable improvements while
preserving all parity guarantees.

## Where to read more

- Runtime and compiler design: [`architecture.md`](architecture.md)
- Portable wire formats and ABI: [`architecture/nexa2.0-interfaces.md`](architecture/nexa2.0-interfaces.md)
- Language and components: [`language-guide.md`](language-guide.md), [`components/README.md`](components/README.md)
- Release process: [`release-checklist.md`](release-checklist.md)
