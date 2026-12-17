# Proposal: One portable OTA activation coordinator

Status: proposed. This ADR changes no wire format, policy, or release claim.

## Problem and decision

Rust `InstallStore` and `RecoveryLedger` already own signed admission, transactional staging, persistent migration policy, pending health and rollback. iOS and Android currently also sequence handoff, candidate preparation, commit and startup selection in different orders. iOS previews routes and catalogs; Android's Live handoff currently exports an empty navigation path. Both duplicate signal arbitration. A snapshot revision sampled before commit does not fence intervening UI, route or VM events. A fresh startup selection after commit can replace the selected health token.

Keep one durable Rust state machine. Add one shared, versioned Live-admission coordinator behind the runtime FFI. Swift and Kotlin adapters report native observations, prepare verified candidate UI/resources offscreen, perform the serialized UI swap, and report health; they do not choose candidates, reconstruct eligibility, rotate health tokens, or run independent retry policies. Do not hold a Rust store lock across native UI callbacks. New bridge operations stay opt-in and deny-by-default.

## Proposed contract

1. `admitLive` consumes the source stamp, native signals, and typed handoff. It returns a deterministic deferral or an opaque plan containing the exact verified candidate/resources, migrated route inputs and initial state. Bind the plan to app, host and channel; signed manifest, program and resource identities; source release, runtime generation, state revision and route/event epoch; and the admitted contract version. A runtime generation and release sequence are distinct. Bound and expire process-local attempts.
2. Prepare resources and candidate runtime/tree offscreen while the old root remains visible. On the UI executor acquire a short quiescence lease over source input, route mutations and VM dispatch; compare the source stamp again at the commit boundary. Drift invalidates the plan with no visible or durable activation. No delayed source callback may enter candidate scope. The Rust runtime is seeded before candidate lifecycle or first paint.
3. `commitPrepared` consumes the exact plan and atomically records pending health before publication; it issues one health token without a second startup selection. Publish the next root under the lease, retain the previous root until health, and report successful first-ready/health or failure using that exact lease/token and candidate generation. Invalid, stale or replayed tokens cannot affect either root. Crash before commit leaves a staged candidate; crash after commit before health falls back at restart. Native render failure restores the last healthy root. Rollback-unsafe migrations remain NextLaunch-only.
4. First migration ships no automatically scheduled Live retries. A busy, structurally incompatible, or insufficiently supported host defers safely with the candidate staged for ordinary NextLaunch. In particular, missing route identity is not evidence that the route is empty. A future policy may retry once at an explicit foreground-safe boundary through the common coordinator only.

See [the portable route proposal](portable-route-instance-proposal.md) for per-screen parameter/type identities, unique mounted route instances, and NXAH/NXVS restoration. A handoff without enough information must not initialize a resumed parameterized route with defaults. The old schema, artifact, host capabilities, and restore context must be checked before activation; enable a new handoff contract only on hosts that advertise it. Pure AOT gains no portable runtime or dynamic loading from this ADR.

## Identity and rollout (separate migration)

Keep app/package identity, signed native compatibility identity/version (bridge and platform features), and install-local rollout identity separate. Today the rollout bucket uses configured host ID, app, channel and release; a host ID shared by all installs can group them into the same bucket. A future rollout policy can use a stable, random, app-private install seed stored outside candidate data and unchanged by candidate swaps. Preserve old signed rollout behavior until an explicit, versioned policy migration; do not silently repurpose compatibility fingerprints as cohort seeds. No telemetry or automatic capability grants are implied.

## Sequence and acceptance gates

1. Move the existing identical Swift/Kotlin signal precedence into Rust, validated with the same cross-platform vectors; preserve existing InstallStore signed rollout/migration checks.
2. Add read-only preview/admission and transaction-token coverage in Rust/FFI. Run a shared transition trace against both adapters before swapping their existing code; keep NextLaunch fallback if any capability is missing.
3. Enable route-bearing Live only after versioned typed state/path fixtures pass both native adapters and physical-release checks. Remove old duplicate orchestration only when each can use the shared coordinator.

Prove no change on defer; source-state or route/event drift; candidate replacement and stale/replayed tokens; failed mount and restart on both sides of the commit; one health confirmation bound to the exact candidate; rollback-safe-only Live migration; duplicate route push and pop with distinct parameter instances; first-paint/local-hook parameter correctness; NXAH migration/rejection; denied unknown host signals, route types and capabilities; and equal outcomes in iOS/Android transition traces. No new behavior is implemented or validated by this ADR.
