# Phase 0: AOT-to-VM transfer and OTA threat model

Status: design review of the current Nexa 2.0 worktree. “Implemented” means a
library primitive or focused test exists; it does not mean an installed native
host uses it. Generated iOS and Android OTA hosts now open `InstallStore`, mount
the embedded baseline selected by its verifier, report health after mount, and
optionally stage a configured TUF target in the background. A signed local
repository now stages through the real C ABI; the configured generated-host
delivery and candidate-selection path has not been exercised end to end.

## Trust boundaries

1. **Publisher to update transport.** The publisher controls signed bundle
   manifests and TUF metadata. The transport is untrusted; HTTPS is required
   for remote TUF access, but transport identity does not replace signatures.
2. **Update verifier to private staging.** `nexa-updates` checks the bundle
   signature, app/platform/channel/runtime compatibility, sequence floor,
   capability set, program digest, embedded section digests, and resource
   digests before `InstallStore` stages an artifact. TUF target verification
   is a separate download check. The bounded TUF-stage C ABI, Swift/JNI/Kotlin
   wrappers, and generated-root calls are implemented. The FFI local-repository
   test verifies target digests and rejects a non-bundle target without changing
   the candidate ledger; configured remote staging is not yet device-tested.
3. **Private store to runtime loader.** The store re-reads and re-verifies
   selected bundle bytes; the C ABI copies, decodes, structurally validates,
   checks host grants, and VM-verifies `.nxb` before activation. Generated OTA
   startup now uses this path for the embedded baseline and confirms health
   only after native mount. Optional TUF staging happens after that confirmation
   and feeds a signed candidate to the store for NextLaunch selection.
4. **Portable program to native services.** The VM has no ambient OS access;
   the host supplies capability signatures and implementations. A portable
   program cannot create a grant. JNI/Swift adapters are part of the trusted
   computing base and must marshal only fixed-width, bounded records.
5. **AOT app state to candidate VM state.** The native AOT app is trusted to
   export only declared app state. The candidate must not become visible until
   its program, grants, state, and native tree have all been prepared.
   Generated AOT exporters and this native transaction are absent.

## Threat controls and evidence

| Threat / control | Status and evidence |
|---|---|
| Forged or modified update | **Implemented in Rust primitives and generated local-TUF host path.** Ed25519 verification is over a canonical domain-separated manifest; SHA-256 covers program, resources, and bundle digests. `verify_bundle` checks signature, exact program/capability/resource correspondence, host compatibility, and release floor (`crates/nexa-updates/src/lib.rs`). Mutation and signature tests live in the same crate. Generated iOS and Android hosts stage a valid signed local TUF target and reject target tampering without candidate mutation. Remote transport remains unverified. |
| Stale, replayed, or incompatible update | **Implemented in update/store primitives and generated staging path.** Release sequence, app/platform/channel/runtime identity, capability ABI, trusted-key sequence validity/revocation, TUF metadata expiry/rollback floors, and embedded baseline identity are checked. Store selection re-verifies artifacts and permits a lower sequence only for last-known-good/baseline recovery (`crates/nexa-updates/src/install_store.rs`, `crates/nexa-updates/src/lib.rs`). Generated OTA config packages an out-of-band root and stages an optional target after mount. Remote publication and device execution against a live TUF repository remain unverified. |
| Malformed bytecode or partial activation | **Implemented in loader primitives and generated startup.** Bounded `.nxb` decoding, section validation, typed bytecode verification, host capability-signature checks, and candidate verification precede runtime commit. Failed loads/deltas leave active runtime state unchanged (`crates/nexa-bytecode`, `crates/nexa-vm`, `crates/nexa-runtime-ffi/src/lib.rs`). Tests include invalid/stale program and delta rejection. Generated startup consumes store-verified bytes and confirms health only after native mount. |
| Capability escalation / host compromise | **Partially implemented.** Signed requirements must exactly match the `.nxb` manifest and be a subset of the host allowlist; FFI grants are host-owned and registered before program load. VM has no direct filesystem, network, pointer, JIT, or symbol lookup surface (`crates/nexa-updates/src/lib.rs`, `crates/nexa-runtime-ffi/src/lib.rs`, `crates/nexa-vm/src/lib.rs`). **The current portable native adapters expose only a narrow built-in effect, and a complete generated `.nxid` capability registry is not implemented.** |
| State confusion or incompatible state reuse | **Rust preparation and native preflight implemented; AOT integration absent.** `StateIdentity` includes app, declaration owner, mounted instance, optional typed item key, and state declaration. `prepare_reconciliation` transfers only matching full identities and fingerprints; new or changed slots use validated initializers, and the store commits against a matching revision (`crates/nexa-program/src/state_transfer.rs`). `AotStateHandoff` adds bounded NXAH v1 serialization with source app/host/release/generation/schema/revision, candidate artifact digest, navigation path, typed values, and a domain-separated SHA-256 integrity digest (`crates/nexa-program/src/aot_state_handoff.rs`). `StateSnapshotStore::prepare_aot_handoff` checks context and app ownership, reconciles by identity/fingerprint, and returns a revision-bound prepared transfer without mutating active state. **It does not have the canonical candidate type descriptors and therefore cannot establish that an incoming recursive value matches the schema's actual scalar/record/enum shape.** Snapshot validation checks value structure and resource bounds only. Swift/Kotlin preflight DTOs likewise validate explicit full identities, context, value bounds, and duplicates, but do not encode or activate a handoff. **Generated AOT exporters, descriptor-backed value checking, candidate schema adapter, and atomic state/tree activation remain absent.** The checksum detects corruption; it does not authenticate its sender. NXAH is an in-memory adapter format, not a persisted or network format. The narrower `NXVS` VM snapshot remains separate.
| Candidate crash or failed health check | **Durable store and generated baseline startup implemented.** Store writes a pending health token before returning candidate bytes; reopening with an unresolved marker descends candidate → last-known-good → baseline and re-verifies selected artifacts. File locking and atomic ledger replacement protect store updates (`crates/nexa-updates/src/install_store.rs`, `recovery.rs`). Generated OTA roots select through the store and confirm health after native mount/frame confirmation. Configured roots stage TUF targets after baseline health; generated iOS and Android tests stage a valid local signed target and reject tampering. Android additionally confirms candidate selection from the store. Cross-process generated-host recovery and remote repository delivery remain unverified. |
| Live update with unfinished work | **Partially implemented.** Rust runtime deltas prepare isolated handles and native sessions retain a last-known-good runtime for explicit confirmation/rollback. Store Live preparation defers on a supplied reason and only allows Live when host and signed-bundle policy both allow it. **Generated host quiescence checks, native tree/state atomic swap, persistence migration gate, and noninterruptible plugin-operation inventory are not integrated.** |
| Secret leakage / state persistence | **Specified, mostly unimplemented.** The interface contract excludes keychain material, native object handles, transient control state, transactions, and opaque continuations from handoff, and says handoff state is memory-only. `PortableStateSnapshot` is bounded and has a closed typed value set. **There is no sensitive-state annotation, secure erase guarantee, snapshot encryption, or policy preventing secrets from being placed in ordinary app state.** Do not store credentials or key material in transferable app state. Update artifacts are intentionally persisted in app-private storage; state snapshots are not.
| OS/store policy and trust root compromise | **Specified, not an engineering guarantee.** `nexa2.0plan.md` §10 records the interpreted-code distribution constraints and requires independent review, key rotation/revocation, pilot submissions, and publication controls. **No store approval is proven; publisher key custody, production root ceremony, emergency revocation operations, remote rollout controls, and independent security review remain open.** |

## Required activation sequence

The implemented NextLaunch order is: (when configured) verify TUF metadata
and target; decode and verify the signed bundle; stage under app-private
storage; on startup select and re-verify baseline/LKG/candidate, persist the
candidate health attempt, then decode/VM-verify `.nxb`, install verified
resources, mount the native tree, and confirm health. The generated OTA roots
use this InstallStore path for startup; their repository-present test/config
switches default false, so background remote fetching is not always exercised.
For AOT-to-VM activation the required additional order is to register only
precompiled host grants; bind an NXAH envelope to the verified candidate and
source host; validate identities and canonical candidate value types; prepare
the candidate native tree; then commit runtime, state, and tree at one UI
transaction boundary. **That AOT path is not implemented.** The current state
preparation primitive has no descriptor-backed recursive type check. Failure
before commit must leave the old tree/state active. A crash or failed health
attempt rolls back to LKG, then baseline. External side effects and persistent-
data writes cannot be undone by program rollback; migrations must remain
compatible with every retained slot.

The concrete data structures cover only pieces of this sequence. Generated
OTA roots connect embedded-baseline startup, verifier, VM loader, mount, health
confirmation, and best-effort TUF target staging. A signed local TUF target has
been staged by generated iOS and Android hosts, with tampering rejected before
candidate mutation; Android also verifies store selection. Remote transport and
cross-process generated-host recovery remain open. Native Swift/Kotlin NXAH
preflight exists; AOT state export/import plus atomic state/tree activation are
absent.

## Phase 0 conclusion

The state-transfer preparation primitive and verifier-before-activation
boundary are useful foundations, but Phase 0 does **not** establish a complete
AOT→VM handoff or production OTA trust chain. Generated OTA hosts consume the
embedded baseline through `InstallStore`, load only after policy and VM checks,
and exercise persistent health recovery. Generated iOS and Android roots stage
configured signed local TUF targets after startup and reject tampering. Remote
transport and cross-process generated-host recovery still need end-to-end tests.
A separate gate is needed for typed AOT exporters, descriptor-backed incoming
value validation, and a UI-transaction state/tree swap. Native preflight DTOs
validate explicit NXAH inputs, but state handoff remains library-tested rather
than end-to-end verified. Follow-up should add a schema/type-descriptor
adapter that recursively checks each value (including record field IDs and enum
variants) before reconciliation, then connect it to generated exporters and a
single UI commit boundary. Keep this separate from NXVS: its `StateId`-keyed
records omit mounted-instance and item-key identity.

## Source map

- `nexa2.0plan.md` §§9.4–9.5, 10.2–10.5, and Phase 0 / Phase 7 exit criteria.
- `docs/architecture/nexa2.0-interfaces.md` sections “AOT state transfer and
  activation”, “Update and activation boundary”, and “Async execution and
  native capability boundary”.
- `crates/nexa-program/src/state_transfer.rs` — bounded state values,
  identity, reconciliation, and revision-checked commit.
- `crates/nexa-program/src/aot_state_handoff.rs` — bounded NXAH v1 native
  handoff codec and exact source/candidate context validation.
- `crates/nexa-updates/src/lib.rs` — signed bundle verification, TUF metadata,
  host compatibility, and capability subset checks.
- `crates/nexa-updates/src/install_store.rs` and `recovery.rs` — app-private
  artifact ledger, startup selection, health attempts, and recovery.
- `crates/nexa-runtime-ffi/src/lib.rs` — grant checks and checked program / delta
  activation.
- `runtime/ios/updates/NexaOTAAppRoot.swift` and
  `runtime/android/portable/NexaOTAAppRoot.kt` — generated OTA baseline startup,
  health confirmation, and optional post-mount TUF fetch/staging.
