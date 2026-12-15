# Nexa 2.0 Phase 0 baseline

Date: 2026-12-14. Scope follows Phases 0–9 in [`nexa2.0plan.md`](../../nexa2.0plan.md).

## Step 1 + Hot-Path Optimization checkpoint (2026-12-15)

Track 1 follows the deletion pass at `225df09c`. The inventory below is
historical. See the [interface checkpoint](nexa2.0-interfaces.md) for wire
details. The semantic pass accepts collection callbacks and diagnoses a
standalone closure before IR with `closures are only valid as collection transformation callbacks`.

| Path | Change and structural impact |
|---|---|
| Compiler and VM | Shared screen/parameter lookup, borrowed candidate verification and Arc reuse for unchanged code, analyses, types, capabilities and constants. VM transactions share state and heap until mutation. Empty heaps skip collection. |
| Collections and suspension | Validate registers on entry and write. Reuse an in-place list accumulator and its byte budget. Borrow sort keys and map probes, hash groups in first-seen order and unwind suspended callers without repeated front removal. |
| Program and dev transport | Borrow section slices, source maps and extensions. Emit digests into the manifest and encode directly behind the NXPF header. Reconnects share the retained binary frame. |
| FFI | Cache NXB by generation and NXVS by revision. Append TLV payloads into output buffers, borrow input slices, stage navigation events until success and release locks before copying immutable output. |
| Native sessions | Reuse the mounted tree and indexed extraction paths. Read state-only NXVS on a stable generation. Swift reads Data slices and Android reads a direct buffer. Compare entries once, publish changed bindings and fall back to full decode on structural changes. |

The state-only transfer still visits the NXVS entries. It avoids transferring
the program and traversing its templates on each action. No device performance
measurements were taken. Host gates use the real Rust FFI with macOS Swift and
JVM/JNI fixtures in addition to the portable and OTA script checks.

The locked workspace passed 2,048 tests. The two ignored tests passed
separately. Workspace Clippy reported zero warnings. Both iOS host scripts
and all 136 Android JVM tests passed.

| Release host check | Median | Budget |
|---|---:|---:|
| OTA cold start | 9.200 ms | 15 ms |
| NXAH handoff | 0.514 ms | 16 ms |
| NXAH FFI import | 0.547 ms | 16 ms |
| Warm edit with state preservation | 0.147 ms | 100 ms |

The 300-iteration release microbenchmark with 200 functions averaged
370.3 µs for clone plus full verification, 168.7 µs for an unchanged fork
and 172.7 µs for a fork with one changed function. All three measurements
include the candidate clone. The runtime FFI borrows the candidate.

## Repository inventory

- The workspace contains 21 crates: the 16-crate baseline plus
  `nexa-bytecode`, `nexa-program`, `nexa-runtime-ffi`, `nexa-updates`, and
  `nexa-vm`. Existing `nexa-dev-ir`, protocol/server, LSP, plugin IDL/codegen,
  and AOT backends remain in place.
- `nexa-ir::ui_semantics::ComponentContract` centralizes node kind, render
  family, native primitive names, typed arguments/defaults, child slots, event
  bindings, modifier order, identity, layout, accessibility, lifecycle,
  animation, and typed-argument dependency policy. Contract v2 also adds
  FastList's plan/axis strategy table, axis parameters, platform-list routes,
  per-row wrappers, and Kotlin pager entry point; both AOT list generators now
  consume it. A catalog-ownership drift test covers the 65 public syntax
  entries. The concrete instance binding edges are still compiler/runtime
  work, and argument/default completeness and runtime adapter coverage remain
  open. The component-contract version is host mapping metadata; `.nxb`
  `semantic_contract_version` remains 1 because portable wire and execution
  semantics did not change.
- The current source-level parity guards are narrower than full behavior
  parity: `component_primitive_parity_gate.rs` checks that 12 named primitives
  occur in both AOT generators and DevRenderers, while
  `dev_aot_semantic_equivalence.rs` compares acceptance, diagnostics, warnings,
  and typed IR for a finite set of compiler probes. These do not prove default,
  interaction, accessibility, or screenshot parity for every catalog node.
  AOT FastList generation explicitly rejects `AnyView`. The iOS DevRuntime
  source gate now proves that 31 built-in kinds enter recursive typed FastList
  composition and the other 33 fail closed with a row diagnostic. No FastList
  row reaches the legacy renderer. The general DevRenderer still contains
  `AnyView` for non-list dynamic dispatch and styling; those references remain
  outside the FastList row path.
  This distinction remains a parity/performance item for the portable host.
- The AOT and DevRuntime paths still own separate state, navigation, and async
  machinery. Swift AOT emits native `@State`; Kotlin AOT uses Compose state;
  both DevRuntimes keep dynamic state stores. AOT navigation uses platform
  stacks, while DevRuntime maintains its own route state and host. AOT async
  actions use Swift `Task` or Kotlin coroutines; DevRuntime has separate task
  scopes and cancellation. The portable compiler/VM supports one top-level
  async `Time.sleep` entry and one no-handle Main-executor `Task.launch` shape
  for a Button action. The opt-in iOS and Android sessions dispatch that
  rendered Button action through the resumable task API. Other
  `Task.launch`/`Task.cancel` statements and async lifecycle hooks are not yet
  lowered; the ABI task-cancel API exists separately. These source-level
  differences are migration risks; device parity is not established.
- The parity-test comments previously overstated the primitive source scan;
  its name and documentation now state that it is a presence smoke check. It
  does not check the actual dispatch arguments, defaults, geometry, gestures,
  accessibility, or screenshots. The typed-IR equivalence fixture is also a
  finite compiler comparison, not a runtime parity proof.
- DevRuntime is generated from shared IR catalogs, but its interpreters remain
  native and dynamic. [`NexaDevRenderer.swift`](../../runtime/ios/NexaDevRenderer.swift)
  still uses `AnyView` around general dynamic dispatch and styling. Eligible
  FastList rows use typed composition or fail closed; no erased FastList
  fallback remains. The AOT FastList path remains generic and type-specialized in
  [`list_runtime.rs`](../../crates/nexa-backend-swift/src/generator/components/list_runtime.rs);
  the generator gate asserts that the AOT FastList contains no `AnyView` in
  [`component_contract_plans.rs`](../../crates/nexa-compiler/tests/component_contract_plans.rs).
- Dev changes are still represented by `nexa_dev_ir::DevDelta` by default. The
  typed `ProgramDelta` now has a deterministic bounded codec, atomic candidate
  application, and an opt-in negotiated frame path in the dev protocol/server.
  Legacy clients still receive Dev IR snapshots, while negotiated clients get
  retained portable baselines and NXPF resync frames. The CLI watcher now lowers
  from the same typed compilation result, installs revision-0 baselines for the
  supported subset, refreshes baselines for legacy updates, and publishes
  `ProgramDelta` to negotiated clients. The generated DevRuntime hosts remain
  on Dev IR. The iOS portable tree now has an opt-in authenticated typed
  WebSocket client/root and transactional NXPF/NXPD receiver; Android has
  bounded frame decoding and a transactional baseline/delta receiver. Neither
  generated DevRuntime host packages or selects this path yet. TUF
  target verification uses the maintained `tough` client and persistent
  rollback state. `nexa ota {build,verify,publish,rollback}` supports local
  bundles, local rollback channels, and signed local TUF repositories. TUF
  publishing uses a pre-provisioned trusted root and separate role keys. The
  additive TUF staging ABI and generated-host background fetch path now use the
  host-provisioned root and stage a verified target after baseline health; a
  focused FFI test publishes a signed Nexa bundle into a local repository and
  stages it through the exported C ABI. A digest-tampered target is rejected
  with no candidate ledger mutation. Generated iOS and Android OTA roots also
  stage a signed target from a local TUF repository and reject a tampered target
  without adding a candidate. Remote transport and generated-app resource
  activation remain unverified.
  The shared `InstallStore`
  provides durable app-private bundle staging, re-verification, and restart
  recovery. The optional `ota-store` C ABI has a Swift actor wrapper and Android
  JNI/Kotlin wrapper. Generated OTA project roots now call the store to select
  and mount the embedded baseline, then confirm a candidate only after native
  mount/frame confirmation. `config.ota` can supply the release channel,
  trusted Ed25519 keys, and an optional TUF repository whose root is embedded
  in the signed app. The generated app keeps baseline startup offline-capable,
  then best-effort stages a verified candidate for `NextLaunch`; an absent
  repository disables fetching and an absent trusted bundle key still rejects
  signed candidates. Generated static-image resource activation now has an ABI 4 path for PNG, JPEG, and WebP assets. A signed 120×120 PNG candidate renders on both the Android emulator and an iOS Simulator through the Rust FFI OTA path; the Android screenshot assertion now observes magenta pixels, and the iOS simulator screenshot shows the accessible image. JPEG and WebP display remain unverified.
  The existing `nexa update` command
  continues to update the toolchain.
- `nexa-updates` provides a pure recovery ledger and a file-backed `InstallStore`
  for three retained positions (`baseline`, `last-known-good`, and `candidate`)
  with default `NextLaunch`, safe `Live` preparation, health-gated promotion,
  signed-bundle re-verification, and restart rollback after an unresolved
  candidate health attempt.
  Runtime sessions now retain an in-memory last-known-good runtime after a Live
  `ProgramDelta`, and require explicit health confirmation or rollback. Durable
  staging is implemented in the shared crate. Generated OTA roots use startup
  selection against an embedded `.nxb` baseline, and project configuration can
  provision trusted OTA keys, a channel, and a TUF repository. Generated roots
  best-effort stage a verified target after baseline health confirmation; a
  signed local TUF target passes through generated iOS and Android hosts as well
  as the real C ABI test. The generated-root tests reject target tampering with
  no candidate mutation. ABI 4 installs selected-artifact-scoped static image resources (PNG, JPEG, and WebP); signed PNG display is verified on Android and iOS simulators. JPEG and WebP display, remote transport, and non-image resource activation are not verified or connected.
- AOT state is backed by native SwiftUI/Compose storage and still has no
  generated export/import adapter. `nexa-program` has bounded typed state
  snapshots, exact identity/fingerprint reconciliation, and an NXAH v1
  handoff envelope bound to source host/schema/generation and the verified
  candidate digest. Swift and Kotlin now provide bounded preflight DTOs for
  caller-supplied full identities and typed values, but do not encode or
  activate a handoff. Generated AOT exporters, candidate schema adapters, and
  atomic state/tree activation remain.
- Portable iOS and Android trees now contain typed binding and recursive native
  rendering adapters. Runtime-backed sessions decode consistent program/state
  snapshots, seed bindings, mount the supported tree, route supported sync and
  async Button actions through the Rust VM, and publish the refreshed
  tree/bindings together. Generated DevRuntime
  and AOT project hosts still do not select these adapters. Generated OTA roots
  select the portable session and embedded baseline. A generated Android OTA
  release AAB has been built and its generated debug app launched; a generated
  iOS OTA simulator app has been linked and launched at the configured iOS 16
  minimum. Signed iOS device archiving still requires an Apple development
  team. Generated iOS and Android hosts now stage signed local TUF candidates
  and reject tampered targets. Remote transport, cross-process generated-host
  recovery, and runtime `development`/`updates` integration remain incomplete.
- Plugin bindings are statically typed in their contracts, but the development
  Swift plugin bridge still uses `[String: Any]`. Plugin capability metadata is
  too broad to be an OTA runtime authorization manifest.

## Phase 0 prototypes

The requested Phase 0 reviews are recorded separately so the implementation
status stays tied to current source and focused gates:

- [Repository architecture audit](../../phase0/audits/repository-sec14.md)
  compares the §14 crate and runtime layout with the current worktree.
- [AOT and DevRuntime divergence audit](../../phase0/audits/aot-dev-divergence.md)
  locates the first systematic divergence at the typed-IR to dynamic DevRuntime
  adapter boundary and records the limited evidence from existing gates.
- [Zero-`AnyView` SwiftUI prototype review](../../phase0/ios/README.md) records
  the recursive typed composition and virtualized row typecheck, plus the
  production DevRuntime gaps.
- [Batched FFI audit](../../phase0/audits/ffi-batch.md) compares the reduced
  prototype with the production C/JNI boundary and lists missing linked batch
  and latency measurements.
- [VM and update security audit](../../phase0/audits/vm-security.md) covers
  verifier ordering, capability grants, TUF/recovery primitives, panic
  boundaries, and the remaining fuzzing and production-review work.
- [AOT-to-VM threat model](../../phase0/audits/aot-vm-threat-model.md) separates
  the implemented Rust verification/store primitives from missing generated
  host startup and native state export/import.
- [FastList contract review](../../phase0/audits/component-contract-fastlist.md)
  records the original single-primitive gap and its Phase 1 resolution in
  `ComponentContract` v2, including the strategy coverage gate.
- [OTA host generation seam](../../phase0/audits/ota-host-generation.md) maps
  the mode, project-plan, Rust library packaging, and startup work required to
  select the portable runtime from generated apps.
- [ProgramDelta migration audit](../../phase0/audits/dev-programdelta.md)
  records that server-side portable baseline and resync transport now exist,
  the CLI watcher publishes typed baselines/deltas, and iOS has an opt-in typed
  WebSocket receiver. Generated hosts remain on Dev IR.

- [`phase0/ios/NexaPortableNodeHost.swift`](../../phase0/ios/NexaPortableNodeHost.swift)
  models recursive typed nodes and a keyed native `List` row. It compiles for
  the iOS Simulator SDK and contains no `AnyView`. This establishes the basic
  recursive `@ViewBuilder` composition shape; full contract dispatch,
  modifiers, plugin nodes, identity-under-update, count-driven virtualization,
  and runtime benchmarks still need native integration. Its row array is
  materialized before it reaches `List`.
- [`phase0/ios/NexaDevTypedRowPrototype.swift`](../../phase0/ios/NexaDevTypedRowPrototype.swift)
  tests a recursive typed row enum, binding resolution, branches, and typed
  style modifiers with no `AnyView`. Both prototype files pass an iOS Simulator
  SDK typecheck with warnings as errors. This proves a reduced composition
  shape; it does not replace the dynamic DevRuntime renderer. Removing erasure
  from production DevRuntime rows needs a broader typed dispatch/modifier/slot
  migration, as recorded in [`phase0/ios/README.md`](../../phase0/ios/README.md).
- [`phase0/ffi-batch/`](../../phase0/ffi-batch/) records the initial interface
  experiment. The production-shaped `nexa-runtime-ffi` crate validates bounded
  typed batches and commits state atomically. It also decodes and verifies
  `.nxb` before transactional activation, reports fixed-width app/program
  metadata, executes zero-argument VM functions, and applies verified
  ProgramDelta candidates atomically with state transfer for matching IDs/types.
  The additive ABI now copies a consistent canonical `.nxb` and `NXVS` VM-state
  snapshot and forks deltas into isolated runtime handles. iOS and Android
  wrappers decode bounded `NXVS` data and own candidate handles; iOS mutations
  use a `MainActor` store, while Android validates direct buffers in JNI. The
  Swift and Kotlin adapters now decode the bounded `.nxb` v1 subset into an
  in-memory native app DTO, including direct scalar Text bindings and default
  Button actions. ABI 2 extends that subset to multiple screen templates,
  NavigationLink, and virtualized count FastList with direct I32 state bindings.
  Both native hosts read later list-count updates from binding state. Unsupported
  component shapes still fail closed. ABI 3 now provides resumable VM/FFI tasks,
  typed host grants, canonical NXEF transport, and Swift/Kotlin registration and
  start/poll/resume/cancel wrappers. The compiler lowers one standalone async
  `Time.sleep` function shape and the no-handle Main-executor `Task.launch`
  Button callback form. Both opt-in sessions dispatch that rendered Button
  action, schedule the trusted sleep effect, and resume the VM; broader UI
  actions and lifecycle dispatch remain unsupported. Generated AOT/Dev hosts
  do not select these sessions. The pinned Android NDK gate cross-compiles and
  links the real arm64 Rust FFI library. A separate launchable Android fixture
  loads the combined navigation/state/async/list `.nxb` through JNI and mounts
  it in Compose; the iOS Simulator fixture mounts the same ABI 3 program via
  the Rust static library.
- The reduced [`phase0/ffi-batch/`](../../phase0/ffi-batch/) harness passes four
  Rust tests and its Swift adapter typechecks. Its JNI prototype accepts only
  inline records and does not resolve slice offsets; it has no batch-size timing
  data. The production C ABI has stricter bounds, copying, atomic commit, and
  panic containment, while production JNI validates direct-buffer ranges and
  translates Java exceptions. The Android emulator fixture now loads a checked
  portable program, mounts native Compose content, and exercises shared state;
  the reduced inline-record JNI prototype remains a separate feasibility test.
- AOT-to-VM transfer and the OTA threat boundary are specified in
  [`nexa2.0-interfaces.md`](nexa2.0-interfaces.md). The platform-neutral state
  transfer primitive is implemented with bounded typed values, full state
  identities, type-fingerprint reconciliation, and revision-checked atomic
  commits. Native exporters, candidate type-aware decoding, navigation-path
  transfer, and persistent-data migration gates are not implemented. The
  shared OTA install store now persists and verifies artifacts and crash-safe
  three-position recovery. The generated OTA root now uses startup store
  selection for the embedded portable baseline; generated hosts can stage a
  verified local TUF candidate after startup, but remote transport is not yet
  verified and no native runtime/tree is persisted across process restarts.
  Native handles, open transactions, and async continuations have no portable
  representation.

## Section 14 repository audit

## OTA distribution constraints reviewed

Policy pages were checked on 2026-12-13. Apple’s Developer Program License
Agreement §3.3.1(B) permits downloaded interpreted code only under stated
conditions: it must stay within the app’s intended and advertised purpose, not
bypass OS signing/sandbox/security, and not create an App Store storefront.
App Review Guideline 2.5.2 separately says apps may not download or execute
code that introduces or changes app features; the guideline has a limited
education exception. These provisions do not guarantee approval for a
particular OTA product, so each pilot app and update policy needs App Review
and counsel review. See [Apple’s agreement](https://developer.apple.com/support/terms/apple-developer-program-license-agreement/)
and [App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/).

Google Play prohibits apps from downloading executable DEX/JAR/native
libraries outside Play, with an exception for code interpreted by a VM or
interpreter that provides indirect Android API access. Runtime-loaded
interpreted code still must not enable policy violations. Android’s security
guidance warns that dynamic code runs with the host app’s permissions and
requires integrity checks before loading from verified private storage. This
supports the planned `.nxb` VM plus precompiled capability allowlist; it does
not establish store approval. See [Google Play’s Device and Network Abuse
policy](https://support.google.com/googleplay/android-developer/answer/16559646)
and [Android’s dynamic-code security guidance](https://developer.android.com/privacy-and-security/risks/dynamic-code-loading).

These requirements are distribution constraints, not proof of implementation
or acceptance. Phase 8 still requires representative pilot submissions and a
store review before production readiness.

| Target area | Current state | Remaining integration |
|---|---|---|
| `nexa-program`, `nexa-bytecode`, `nexa-vm`, `nexa-runtime-ffi`, `nexa-updates` | All five crates exist in the workspace. `.nxb` v1, typed bytecode, verifier/VM, bounded C ABI batches, pre-activation `.nxb` verification/loading, canonical program plus NXVS state copy, isolated delta-fork handles, standards-based TUF HTTPS/file verification, signed bundle primitives, a three-position recovery ledger, and the file-backed `InstallStore` are implemented. The store verifies before staging, atomically persists the recovery record, marks candidate health attempts, and re-verifies program bytes at startup selection. Deterministic malformed `.nxb` and recovery-record mutation suites run in the crate tests. | Portable lowering covers a scalar/UI subset plus ABI 2 screens, NavigationLink, count FastList, one ABI 3 `Time.sleep` async function and Button callback form, and ABI 4 static packaged images. Opt-in Swift and Kotlin sessions decode/mount the UI subset, service the trusted sleep effect from the rendered Button callback, and provide in-memory Live activation with explicit last-known-good rollback. Generated OTA roots select and health-confirm the embedded portable baseline, then best-effort stage a configured TUF target from a local repository for the next launch using the same store verifier; generated iOS and Android tests reject target tampering without candidate mutation. The iOS OTA wrapper/resource harness and Android real-FFI connected store/generated-host tests pass. The Android generated-host ABI 4 test now verifies resource ID agreement, decoded 120×120 PNG dimensions, and a presented screenshot with magenta pixels. A signed ABI 4 PNG also renders in the iOS Simulator OTA-root fixture through the real Rust FFI. Remote transport and non-image resource types remain unsupported; JPEG and WebP display are unverified. Generated Dev/AOT hosts do not select these sessions. Records, enums, broader UI async actions, and release build partitioning remain incomplete. |
| Existing syntax, compiler, IR, AOT backends, plugin contracts | Existing crates remain. `ComponentContract` now owns typed component arguments and the added identity/layout/accessibility/lifecycle/animation/dependency metadata. | Metadata tables do not yet drive all generated adapters. Per-component AOT/Dev/OTA parity and plugin runtime capability generation remain incomplete. |
| `nexa-dev-ir` migration | The crate remains and continues to own the default development deltas. A typed ProgramDelta codec, atomic candidate application, protocol negotiation, retained typed baseline metadata, bounded NXPF initial/resync frames, and CLI watcher lowering/diff publication exist. Dev IR publication invalidates stale portable baselines; an unrepresentable typed edit requests a host rebuild. | The generated clients still use Dev IR. The opt-in iOS portable root negotiates typed frames and stages verified baselines until mount confirmation; Android has a transactional baseline/delta receiver. Generated-host packaging/mount, end-to-end equivalence, and legacy interpreter removal remain. |
| iOS runtime folders | `primitives/`, `bindings/`, and `portable/` prototypes exist; bindings copy canonical programs/state snapshots, own forked delta candidates, and the runtime-backed session mounts ABI 1–4 screen templates, refreshes after VM actions, and retains an in-memory last-known-good during Live health checks. ABI 3 wrappers register the trusted `Time.sleep` grant before load and service it without blocking `MainActor`; ABI 4 adds selected-artifact-scoped static image resources. Generated OTA plans stage the baseline, portable/update sources, `NexaOTAAppRoot`, and a Rust runtime XCFramework; the root selects through the update store and confirms health after the first native mount callback, then launches optional TUF staging from its Swift actor. Session/binding observation uses Combine so the generated host compiles at iOS 16. Argent launched a generated OTA simulator app: valid local signed TUF delivery staged release 2 for NextLaunch and a tampered target left the baseline selected with no candidate. Both Rust slices now build with the framework's iOS 15 minimum deployment target, and the Release simulator app builds with signing disabled. | `bash scripts/check-ios-updates.sh` passes strict Swift typechecks, the NXRS/resource installer harness, and the real Rust candidate harness, including signed image resource install/resolve plus TUF/tamper cases. A simulator fixture using `NexaOTAAppRoot`, the signed ABI 4 PNG candidate, and the real Rust FFI rendered the accessible image; the screenshot contained 186,450 magenta pixels. Device archive signing still needs an Apple team; remote transport, JPEG/WebP display, and non-image resource types remain unverified. AOT/Dev hosts do not select the portable runtime; broader UI actions and lifecycle dispatch remain. |
| Android runtime folders | `portable/` renderer, state binding, JNI marshaller, snapshot decoder, candidate-handle wrappers, multi-screen `.nxb` decoder, ABI 2 navigation/count list, and runtime-backed host session with Live rollback exist. ABI 3 JNI exposes the trusted `Time.sleep` effect path; ABI 4 adds selected-artifact-scoped static packaged image rendering. Generated OTA plans stage the baseline, Kotlin portable/update sources, JNI bridge, merged CMake project, and ABI-specific Rust `ota-store` archives for arm64-v8a/x86_64. The signed portable OTA fixture passes 16 connected tests using the real Rust FFI. A generated signed Release AAB passes its signature check and the maintained artifact verifier; the generated Debug app was installed and Argent confirmed its embedded baseline. A separate generated-root instrumentation test stages a signed local TUF target after mount and rejects post-signing tampering without a candidate. | The real `aarch64-linux-android` `ota-store` Rust FFI archive rebuilt via rust-src; the connected gate passed 16 portable-store tests plus one generated-root/image test on `Ajami_Android12`. The image test confirms exact resource ID matching, a decoded 120×120 PNG, waits for the actual Compose Image accessibility role and draw, then asserts the screenshot contains over 1,000 magenta pixels. Remote TUF transport, JPEG/WebP display, and non-image resource types remain unverified. The generated-root gate covers arm64 Android only. AOT/Dev hosts do not select the portable runtime; broader component coverage, lifecycle dispatch, and generated-app parity remain unverified. |
| CLI and test support | CLI supports `nexa build --release --mode aot` and routes `--mode ota` to a separate host generation/build mode. Local OTA bundle build, verify, publish, and rollback commands remain under `nexa ota`; `nexa ota build` prints its verifying public key and `--source` packages referenced static images. `config.ota.repository` can provision a trusted-root JSON file, metadata/targets URLs, and target name; generated roots stage candidates after baseline health confirmation. TUF verification supports HTTPS or local files, while `nexa ota publish --tuf-repo` signs a local repository with keys authorized by a pre-provisioned root. The C ABI test and generated iOS/Android host tests exercise valid local TUF delivery and reject target tampering without candidate mutation. The `InstallStore` provides durable signed-bundle staging and restart recovery. A generated signed Android AAB and iOS simulator app have been built. | Remote TUF delivery/rollout, iOS device archive signing, non-image resource types, six-target parity, and rollout tooling remain. |

Section 14's structure is partially implemented, but crate presence and source
generation do not prove release integration. The remaining migration seams are
portable-language coverage, development deltas to generated Dev hosts, remote
TUF transport and cross-process generated-host recovery, resource types beyond static images,
signed iOS device archiving, AOT state export, and measured cross-platform
behavior parity.

## Roadmap status

| Phase | Status | Exit criterion evidence / blocker |
|---|---|---|
| 0 — Baselines and feasibility | Validated | The Phase 0 feasibility milestone is validated: shared interfaces and the requested divergence, SwiftUI, batched-FFI, OTA-constraint, and AOT-to-VM threat-model artifacts are in place. Android and iOS portable fixtures exercise navigation, shared mutable state, a built-in control, async `Time.sleep`, and count-based FastList through the real Rust FFI. Argent verified both the generated OTA baseline UI and an iOS Dev 50,000-row list; jump actions moved the visible range from 0–16 to 100–116 and 1000–1016. The [hot-reload Perfetto audit](../../phase0/audits/hot-reload-perfetto.md) records roughly 200 ms p95 Android emulator frame-presentation overhead alongside 1–3 ms Nexa patch work; this separate Phase 5 latency target does not block Phase 0 feasibility. The six-target parity matrix remains a later integration gate. |
| 1 — Rendering semantics | Complete (validated; one documented iOS comparator exception) | Every built-in has a complete `ComponentContract` v2, both native implementations, and passing parity fixtures. `effective_defaults` is wired into the contract and consumed by both AOT generators and both DevRenderers for Button (`loading`/`disabled`), NavigationLink (`guard=true`), and TextInput (`focused=false`); the remaining defaults (e.g. `gap`, `step`) are materialized by the compiler into non-optional IR, proven by omitted=explicit probes. The iOS DevRenderer contains no `AnyView` (58/64 FastList kinds typed, 6 documented fail-closed). Exhaustive 65-entry parity gates pass with zero pinned exceptions (`Content` pruning divergence fixed by unconditional reachable-component pruning in both modes, with a warm-cache regression test). Device evidence (2026-12-14): iOS `testNavigationScreenTransitions` passes on AOT and Dev (root cause was NSNumber `destination`/`index` wire casts in Dev, now NSNumber-first via `nexaDevWireInt`; same fix for RGBA color components); Android navigation parity passes including pixel-exact screenshots. One documented exception: the iOS comparator's root-restored footer edge — AOT renders the iOS 26 minimized (icon-only) tab-bar presentation while Dev renders expanded (`minimizeOnScroll: false`), with identical accessibility frames/labels and all other phases pixel-exact (footer MAE 0.743, 1.344% pixels over 8 levels vs 0.5% limit). Three placements of `.tabBarMinimizeBehavior(.never)` in AOT (primitive-internal, outer modifier, legacy tab path) did not change the AOT presentation; this remains a narrow AOT tab-bar presentation bug, not a contract/semantic divergence. AOT generators still hand-write modifier-order/bindings/slot structure per kind (contract tables drive Dev dispatch and gates; no safe table-driven consumption point exists without restructuring both style pipelines). |
| 2 — Program and bytecode compiler | Partial (advanced) | `.nxb` v1 and typed verifier exist. Compiler lowering covers scalar expressions, conditionals, `if`/`while`/`break`/`continue`, app-state writes, Text/layout, ABI 2 screen templates, NavigationLink, constant or direct-state count FastList, ABI 3 async shapes (multiple sequential `Time.sleep` suspensions in async fns, Button callbacks, and async `onAppear`; no-handle Main `Task.launch`), sync app/screen `onAppear`/`onDisappear` lifecycle entries, ABI 5 aggregates (opcodes 15–20: records, payload-less enums, list iteration), ABI 6 payload enums (opcodes 21–22: typed payloads, `when` binding extraction, exact-payload equality patterns) reachable via IR, and aggregate state initializers (section-2 aggregate constants referenced from section 3; record/enum/list defaults materialize at VM startup). Differential tests prove VM results match typed-IR expectations. Remaining fail-closed with explicit diagnostics: payload-enum source syntax and AOT/DevRuntime rendering (IR-level only today), `when`-node binding in portable templates, handle-based `Task.launch`/`Task.cancel` (no handle value type or spawn/cancel opcode in ABI 3), async control flow, non-`Time.sleep` awaits, `Set`/`Map`/range iterables. |
| 3 — Shared Rust VM | Partial (advanced) | Typed scalar + aggregate execution (records, enums with typed payloads, immutable lists with bounds errors), host signature checks, bounded resumable tasks/effects with multiple sequential suspensions, cancellation (FFI-proven: stale resume rejected, no replay), state transactions, bounds, pre-execution verification, and FFI activation/invocation. The VM state store is keyed by the complete frozen `StateIdentity`; NXVS v2 transports scalars and composites (Record/Enum/List via extension tag 8 recursive TLV, depth ≤64) with type-aware portable conversion, and delta reconciliation uses exact identity+fingerprint — composite state survives snapshot copy and `fork_program_delta_v1` (Rust-layer tests). Remaining: per-instance bytecode execution (non-canonical identities stored/snapshotted but not yet bytecode-reachable), native NXVS v2 decoders (Swift/Kotlin follow-up), FFI/OTA host ABI gate raised to 6 in Phase 4, payload-enum source syntax/AOT rendering, broader capability dispatch, and full language differential coverage. The native sessions service only the trusted `Time.sleep` effect. |
| 4 — Portable rendering | Complete / Validated | Representative applications run completely on the portable engine on both platforms. Native hosts decode ABI 1–6 templates: ABI 5 aggregate opcodes and ABI 6 payload-enum extraction bindings (wire tag 7: canonical/row-index modes, field/index/count/enum-payload paths ≤64 steps) resolve from the identity-keyed binding stores into SwiftUI/Compose controls; Android section-2 aggregate constants decode with exact Rust parity (depth ≤16, descriptor validation). Per-instance state (mounted instance + collection item keys) is retained and consumed per row; unsupported shapes (direct composite bindings, computed payloads, dynamic indexes) fail closed at mount with the previous tree retained. Generated OTA hosts select the portable runtime on both platforms with closed staging lists (audited + test-looped; AOT regeneration removes every staged file); an end-to-end ABI 6 fixture (record/enum/list aggregate state + `for` loop + state update = 113) mounts through the real FFI pipeline on iOS (host harness) and Android (JVM + connected device test on the already-running emulator). Gates: targeted Rust suites 1023 passed; `scripts/check-ios-portable.sh` PASS; `scripts/check-android-portable.sh` BUILD SUCCESSFUL (69 JVM tests + connected stages). Documented remaining work, not Phase 4 exit blockers: portable Dev roots are now staged and selected by default in generated `nexa dev` hosts (closed in Phase 5), extraction-form fixture coverage is via harness/JVM tests rather than the committed byte fixture, and performance budgets are Phase 5 gates. |
| 5 — Hot reload | Complete / Validated | `ProgramDelta` has bounded deterministic encoding and atomic candidate application; the protocol/server retain and validate baselines, send bounded NXPF initial/resync frames, and publish deltas only to compatible clients. The CLI watcher lowers from its typed compilation, installs initial baselines, refreshes legacy baselines, and computes typed deltas. Generated iOS and Android dev hosts now default to the portable dev roots (`NexaPortableDevRuntimeRoot`): they negotiate `program_delta_v1`, mount NXPF baselines into a portable session, and apply one NXPD frame transactionally (fork → NXVS v2 → prepare → single-transaction swap) with explicit mount-failure rollback keeping the last known good generation, tree, and state; the Dev IR root remains an explicit, diagnostic-carrying fallback, never silent. iOS dev builds link the prebuilt `NexaRuntime.xcframework` without OTA store/signing/baseline and Android dev builds package JNI/CMake without `NEXA_ENABLE_OTA_STORE`; pure AOT release generation excludes all VM/Dev/OTA artifacts. Per §5.5 parity, iOS Development keeps the configured iOS 16 floor shared with OTA, using the same Combine `ObservableObject` portable-session observation as OTA (no dev-only target bump, no `AnyView` erasure). Native binding stores publish per-`StateIdentity` boxes so only changed identities update subscribed SwiftUI/Compose controls while unaffected subtrees retain scroll/focus state. Deterministic Rust gates measured on this machine (release): OTA cold start median **8.08 ms** (target <15 ms); warm edit cycle median **66 µs** (target <100 ms); a rollback loop with interleaved invalid attempts left generation/revision/program/state byte-identical after every rejection. Per-instance (`mounted_instance`/collection-item) state survives reconciliation when the declaration fingerprint matches; a type change resets it. Closing gates (2026-12-14): targeted Rust suites **1671 passed / 0 failed**; `scripts/check-ios-portable.sh` PASS (including the transactional NXPD receiver harness); `scripts/check-ios-updates.sh` PASS; `scripts/check-android-portable.sh` BUILD SUCCESSFUL (`testDebugUnitTest`; no new devices launched). Post-Phase-5 50-sample warm rerun (2026-12-14, release CLI, both platforms, same large-project harness): iOS Simulator save-to-frame p95 was 98.3/99.9/85.3 ms (text/property/function, p50 ≈83 ms), meeting the 100 ms budget; Android emulator p95 improved to 168.1/190.8/150.4 ms (p50 123.3/122.8/101.9 ms) and still exceeds it, with the presentation remainder (delivery→frame minus applied-ack) dominating the tail. Full per-stage p50/p95 breakdown in `phase0/audits/hot-reload-perfetto.md`; note the bench project's custom components are outside the portable slice, so both hosts negotiated the explicit Dev IR fallback for this project shape. |
| 6 — OTA foundation | Complete / Validated | Signed bundles, digest/capability verification, recovery, local `nexa ota` commands, and a TUF verifier with safe expiry, HTTPS/file transport, and root rotation exist. Remote TUF delivery is verified end-to-end over a loopback HTTPS server (signed metadata, target download, Ed25519/SHA-256 verify, `InstallStore` staging through `nexa_update_store_stage_tuf_target_v1`; production transport keeps platform roots, trusting transport is test-only), with cross-signed root rotation, revoked-key, partial-signature, expiry, and retained-datastore downgrade rejection tests; `nexa ota` build→TUF publish→verify→channel confirm/rollback proven against a remote-shaped repository (publish/rollback remain local-only by design; HTTPS download proven at library/FFI layers). Resource catalog within NXRS v1: exact PNG/JPEG/WebP media enforcement at native section-7 decode, magic-signature validation fail-closed at packaging, and content-only string/theme JSON catalogs (`application/x-nexa-strings+json`, `application/x-nexa-theme+json`; ≤1 MiB, ≤8192 entries, strict duplicate-rejecting parsers mirrored in Rust/Swift/Kotlin) validated off-main, exposed per selected artifact, and consumed at template level — static localized `Text` resolves `catalog[key] ?? compiledConstant` in `nexa-vm` and both native hosts (content-only deltas leave bytecode sections byte-identical), theme tokens resolve via the artifact-scoped resolver (API both platforms + image-placeholder seam; portable templates carry no authored style arguments yet), with compiled-default fallback and atomic rollback on malformed/rejected candidates. `InstallStore` physically garbage-collects unreachable artifacts (exact ledger-reachable digest set; pruned after persisted transitions at confirm/fallback/rollback/initialize; never on healthy open/select; idempotent, symlink-safe, fail-closed on invalid ledger) with byte-exact reclamation proven in Rust and through the C ABI. Cross-process restart recovery proven deterministically (unresolved candidate → last-known-good → baseline across store reopenings, artifact-scoped cleanup, byte-stable repeated relaunch) in Rust, the iOS host harness (`scripts/check-ios-updates.sh`), and Android JVM tests. Cold-start gate with a descriptor-backed candidate (two referenced PNGs ~272 KiB + strings/theme catalogs resolved in the timed path): release median **8.2 ms** lead re-run (9.2–10.4 ms across runs; budget 15 ms). Closing gates (2026-12-15): targeted Rust **1224 passed / 0 failed**; both iOS check scripts PASS; Android JVM `testDebugUnitTest` **99 PASS** (no devices launched). Recorded non-blocking remainder: interpolated/dynamic text localization, multi-catalog locale preference matching, remote publishing/rollout operations, Android JVM bindings seam, device archive signing, six-target matrix. |
| 7 — Full `.nx` OTA | Complete / Validated | Durable signed-bundle staging and restart recovery exist in `nexa-updates`; both generated iOS and Android OTA roots stage a signed NextLaunch candidate through a configured local TUF repository and leave the baseline selected when target bytes are tampered. The §17 pony-effect exit criterion is proven at deterministic layers — one installed host binary mounts a v1 baseline, stages a signed Live candidate adding a new Details screen/component tree, a new `greetingFor` bytecode function, a NavigationLink route, strings/theme catalogs, and an image, imports NXAH AOT state (native Swift/Kotlin encoders byte-identical to the Rust codec; FFI `nexa_update_store_import_aot_handoff_v1` with atomic rollback), seeds the candidate VM directly from the reconciled NXVS snapshot via `nexa_runtime_seed_state_snapshot_v1` before first render, applies the validated NXAH navigation path in-session, Live-commits, and preserves counter state by full `StateIdentity`+fingerprint (retyped slot resets to initializer) — in Rust, the iOS macOS-host harnesses (`NexaOTALiveHandoffHarness`, `NexaOTAPhase7ClosureHarness` in `scripts/check-ios-updates.sh`), and Android JVM tests. Deterministic deferral arbitration (`Defer -> NextLaunch`) maps focused-input, critical-flow/async, native-transition, and incompatible navigation/state/storage signals onto `LiveDeferReason`. Persistent-storage migration is enforced fail-closed (equal-version carry, declared `MigratableFrom(active)`, `ResetRequired` pending-reset recording, wrong-from/undeclared-jump/downgrade rejection; any Live storage change defers `PersistentMigrationNotRollbackSafe`), and staged rollout percentages gate selection deterministically (`SHA-256(host_id‖app‖channel‖seq) mod 100 < percent`; out-of-cohort candidates stay staged and GC-reachable, monotonic under raises, halt via lower-percent manifest). Manifest extensions are backward-compatible (default manifests keep byte-identical legacy encoding). Latency gates: NXAH handoff FFI median **0.81 ms** (budget 16 ms; Rust path 0.45 ms; 8,223-slot stress informational at 10.3 ms) and cold-start **9.32 ms** lead re-run (budget 15 ms). Closing gates (2026-12-15): targeted Rust **1220 passed / 0 failed**; both iOS check scripts PASS; Android JVM `testDebugUnitTest` **117 PASS** (no devices launched). Recorded remainder: physical-device/generated-host instrumented session-swap visual proof, caller-owned declaration registry for navigation mapping, process-local prepared tokens (restart re-exports/re-imports; candidate stays staged), and the six-target matrix — Phase 8 evidence items. |
| 8 — Production hardening | Complete / Validated | Bounded deterministic malformed `.nxb` and recovery-record mutation suites cover truncation, byte flips, canonical round trips, and oversized persisted state; file-backed recovery mutations confirm rejected bytes are not rewritten. Phase 8 waves (2026-12-14/15): workspace clippy + fmt clean (all targets); clean-code audit with semantics-preserving hot-path fixes (dev-ir resource-diff cloning eliminated; dead native helpers removed); adversarial seeded corpora (10k+ cases across NXB/NXPD/NXAH/NXVS/bundle+NXRS/TUF JSON/FFI incl. NXEF tokens) prove fail-closed, panic-free rejection with three proactive hardening fixes (count-before-allocation bound, zero-padding container canonicality, strictly-increasing bundle resource order); a deterministic compliance gate proves zero dynamic native code loading in shipped trees (3 allowlisted bundled-library sites); `nexa ota` publication inspection reports emit §10.5 diffs (templates/functions, capabilities, storage, rollout). Wave 1 (portable parity + latency): ABI 7 additive opcodes (ConcatString, comparisons, full arithmetic), custom-component inlining with per-instance state, `Constant::Style` wire encoding + native consumption, screen-local state + lifecycle hooks, interpolated localization + locale preference — differential-tested vs the eval oracle (683 compiler/program/vm tests). Android incremental delta patching (template cache + pool range-scan) cut portable delta apply from ~1.2 s to ~265–365 ms p95; iOS ack path tightened. Wave 2 (safe legacy removal + device proof): only 2 provably dead Dev IR symbols existed to remove — the remaining ~35k native lines + dev-ir crate are load-bearing fallback for named portable blockers (FastList collections, ForEach rows, scalar SelectionScope, task handles, Set/Map/range, plugin NativeCall/adapters, per-instance lifecycle, screen params, dynamic styles) with a zero-silent-downgrade audit; Phase 1 tab-bar diff FIXED and screenshot-verified on simulator (minimize behavior now applied inside the tabViewStyle chain; false=expanded after scroll, true=collapsed). Full-feature portable bench (custom components + styles + concat, program_delta_v1 end-to-end, zero fallback): iOS save→ack p95 129–133 ms, Android 352–365 ms — both over the 100 ms budget (coalesce + full-feature compile/publish on iOS; mount-gate variance + Rust fork ~32 ms on Android). Load-bearing bugs found by device benches and fixed: NXPD constant-pool deltas (codec v2), dev empty image catalog, iOS FramePresented, watcher native-pending swallowing .nx edits, FFI ABI 6→7 gate, Android AOT tab imports/deps. Phase 8C waves (2026-12-15): ABI 8 closes task handles, Set/Map/range, FastList items/ForEach lowering, scalar SelectionScope, dynamic styles, screen params/lifecycle, interpolated localization + locale preference, and plugin capability minting (differential-tested); generated OTA roots now wire Live selection + NXAH import + seeded commit with drift-retry revision rechecks (device-proven on both platforms: new screen/route, localized text, JPEG/WebP paint, failed-health rollback to baseline; iOS PNG blank traced to invalid patterned fixture bytes), and Android incremental template patching cut delta apply to ~118–365 ms p95 depending on project/load. Dev IR re-audit: only 2 provably dead symbols existed; the remaining ~35k native lines serve named blockers (FastList sections native rendering, plugin adapters/manifest-ABI/generic codecs/ComponentRef, row-action captures, screen returns, throwing bodies, transforms/closures/keys()/values(), triples, optional indexing, classes, non-literal dynamic colors). Phase 8D (2026-12-15): ABI 8 closes task handles, Set/Map/range, FastList items/ForEach, scalar SelectionScope, dynamic styles, screen params/lifecycle, interpolated localization + locale preference, and plugin capability minting (differential-tested, 702 compiler/program/vm tests); generated OTA roots wire Live selection + NXAH import + seeded commit with drift-retry revision rechecks (device-proven on both platforms incl. failed-health rollback and counter-drift preservation; backend AOT exporters emitted for the AOT-as-root case); Android incremental delta patching cut apply to ~118–365 ms p95 by project/load. Dev IR re-audit removed only zero-sender wire surface (`Disconnect`, `UpdateFormat::DevIr`); the remaining ~35k native + 4k Rust lines serve named blockers (FastList sections native rendering landed in 8D Wave 1; still open: plugin manifest-ABI/adapters/generic codecs/ComponentRef, row-action host dispatch, screen returns, throwing plugin/async arms, sortedBy/groupedBy, optional indexing, standalone closures, classes, non-literal dynamic colors). Full-feature portable bench (custom components + styles + concat + FastList items + when + interpolation) runs end-to-end with zero fallback: iOS p95 121–155 ms, Android 88–153 ms across runs — <100 ms not yet met. Remaining for Complete/Validated: <100 ms p95 full-feature both platforms, the named compiler/native blockers above (gating Dev IR deletion), Android DevIR asset-image crash (portable file path unaffected), physical-device benchmarks, independent security review, coverage-guided fuzzing, and the six-target matrix. Phase 8D deletion pass (2026-12-15): `nexa-dev-ir` and all 27 legacy Swift/Kotlin `DevRuntime` files (~35,744 native lines + 3,500 crate lines) are physically deleted; generated dev hosts boot exclusively into `NexaPortableDevRuntimeRoot` (`program_delta_v1`, protocol v18, no `dev_ir_format_version`); portable rejections surface explicit `UnsupportedPortableConstruct` diagnostics with the last portable baseline intact — no legacy fallback exists. Census: zero `NexaDev*` files/symbols in runtime or crates (two intentional stale-cleanup strings remain). Remaining for Complete/Validated: <100 ms p95 full-feature latency both platforms, the named compiler/native blockers listed in that census (gating nothing further — they now fail closed with diagnostics), Android DevIR-path image crash is moot (path deleted; portable OTA paint proven), physical-device benchmarks, independent security review, coverage-guided fuzzing, and store signing/soak. **Phase 8 closure (2026-12-15):** Complete / Validated for the automated, simulator and emulator scope. Full-feature 50-sample warm reload p95: iOS **88.2/92.7/81.4 ms**, Android **85.5 ms** for text/property/function, all under 100 ms with one baseline apply, 165/165 presented deltas and zero portable fallback. Two host defects found and fixed: Android's portable decoder omitted dynamic style-field binding ids from constant Text/Button validation, and iOS mount confirmation (`.task(id:)` keyed by mounted program generation) was not re-fired on a Live session swap, leaving the candidate `ActivePendingHealth`. The six-target matrix passes on simulator/emulator: Dev (both platforms, bench), AOT (both platforms, counter 42→43), OTA (both platforms: Live activation, NXAH counter preservation 42, retyped mode reset, new Details route, PNG/JPEG/WebP paint, failed-health rollback to baseline). External sign-off (physical devices, third-party security review, store signing/submission) remains outside this environment. See the checklist below. |
| 9 — Hybrid AOT optimization | Deferred | The roadmap makes this optional after production readiness. Phases 4, 7, and 8 have not passed their exit gates, so native function reuse would be premature; no compatibility/dependency metadata or hybrid-versus-portable benchmark is implemented. |

## Production-Readiness & Physical-Device Sign-Off Checklist (Phase 8)

Verified automated / simulator-emulator gates (2026-12-15, lead run):

- [x] Workspace `cargo clippy --all-targets` zero warnings; `cargo fmt --check` clean.
- [x] Targeted Rust suites (nexa-program/vm/compiler/updates/runtime-ffi/cli/dev-ir/dev-protocol/dev-server): **1352 passed / 0 failed**.
- [x] Latency gates (release): OTA cold-start **9.32 ms** (<15), NXAH handoff **0.81 ms FFI / 0.45 ms Rust** (<16), warm edit cycle **139 µs** (<100 ms).
- [x] Deterministic adversarial corpora: zero panics, fail-closed rejection, bounded allocation across NXB/NXPD/NXAH/NXVS/bundle+NXRS/TUF/FFI/NXEF-token surfaces.
- [x] Compliance gate: zero dynamic native code loading in shipped trees (3 allowlisted bundled-library sites); capability allowlist enforced at verify + FFI stage.
- [x] Pure AOT isolation: `release_artifact_verifier` passes (zero VM/Dev/OTA artifacts in `--mode aot` builds).
- [x] iOS Simulator: pure-portable hot-reload bench (program_delta_v1, no Dev IR fallback) 5+50×3 edits; Step 2 final full-feature run (ABI 10 constructs) save-to-frame p95 **88.2/92.7/81.4 ms** for text/property/function, 165/165 presented deltas, zero fallback; AOT launch + Increment flow (42→43); Phase 1 tab-bar minimize diff fixed + screenshot-verified both states.
- [x] Android Emulator (API 31): pure-portable bench negotiates and deltas end-to-end; Step 2 final full-feature run p95 **85.5 ms** for all three edits (max 86.6), 165/165 presented deltas, zero fallback; AOT launch + Increment flow (42→43) and signed AAB pass.
- [x] Host-layer Live OTA pony proof (macOS-host iOS harness + Android JVM + Rust): new screen/component/function/route/resources via Live activation with NXAH state preservation and rollback.

Step 2 simulator/emulator closure (2026-12-15):

- [x] Full-feature 50-sample warm reload under 100 ms p95 on both platforms (iOS 88.2/92.7/81.4 ms; Android 85.5 ms all three edits), zero portable fallback.
- [x] Generated-host Live activation on both platforms: candidate Details route + localized interpolated greeting, NXAH v1 counter preservation (**42** with a candidate initializer of 0), retyped `mode` reset (String→Int32 shows 7), PNG/JPEG/WebP paint (pixel-counted screenshots), and failed-health rollback to the baseline after a corrupted staged artifact.
- [x] Android portable delivery→frame under the §7.5 budget (85.5 ms p95 full-feature).
- [x] Six-target matrix on simulator/emulator: iOS/Android × Dev/AOT/OTA all pass (Dev = full-feature bench; AOT = native host launch and Increment 42→43; OTA = Live proof above).
- [x] Host defects found by this verification fixed: Android portable decoder now passes dynamic style-field binding ids into constant Text/Button validation (JVM regression test, 137 tests pass); iOS mount confirmation is keyed by mounted program generation so Live candidates are health-confirmed and promoted.

External sign-off items (not achievable in this environment):

- [ ] Physical iPhone + low/mid-range Android hardware: cold/warm startup, frame pacing, memory, dropped-frame budgets (§12.4 baselines).
- [ ] Apple App Store / Google Play submission with production signing (device archive team identity; Play signing) and pilot-app soak.
- [ ] Independent security review + coverage-guided fuzz campaign (`cargo fuzz` unavailable in this environment; deterministic corpora are the current ceiling).
- [ ] Six-target matrix repeated on physical devices (simulator/emulator matrix is complete above).

## Final six-target matrix (Step 2, 2026-12-15)

| Cell | Representative flow | Result |
|---|---|---|
| iOS Dev | Full-feature project via `program_delta_v1`: 5 warmup + 50 edits × text/property/function, visible marker checks | Pass — p95 88.2/92.7/81.4 ms; 165/165 deltas presented; zero fallback |
| Android Dev | Same project and mechanics on the API 31 emulator | Pass — p95 85.5 ms all three; 165/165 presented; zero fallback |
| iOS AOT | Pure AOT simulator host: launch, Increment | Pass — 42 → 43 |
| Android AOT | Pure AOT APK: launch, Increment | Pass — 42 → 43 |
| iOS OTA | Generated OTA host, signed Live candidate: swap, state handoff, Details route, images, rollback | Pass — counter 42 preserved; mode 7; PNG/JPEG/WebP painted; corrupted candidate rolled back to baseline |
| Android OTA | Same generated OTA flow on the emulator | Pass — counter 42 preserved; mode 7; PNG/JPEG/WebP painted; corrupted candidate rolled back to baseline |

## Six-target gate history (pre-closure)

| Target | Build/runtime evidence | Gate status |
|---|---|---|
| iOS Dev | A clean rebuild and reinstall of `dev.nexa.typedlistcheck` used the user-approved `examples/virtual_list.nx` replacement, with fresh output and the previous bundle uninstalled. The iOS FastList source gate passes for 31 typed built-in kinds and 33 fail-closed kinds. The simulator displayed the 50,000-row list shell and “FastList row could not be rendered”; the fixture's root `Row` is among the intentionally unsupported kinds. The original project source/config remains unavailable. A four-test interaction run had controls/detail/style lookup failures. The post-Phase-5 50-sample warm save-to-frame rerun measured p95 98.3/99.9/85.3 ms for text/property/function edits (p50 ≈83 ms), meeting the 100 ms budget on the iOS Simulator; per-stage breakdown in `phase0/audits/hot-reload-perfetto.md`. | Partial; typed composition diagnostics and fail-closed behavior are verified, while this replacement fixture does not render its Row content and the earlier UI trace is not green. |
| iOS AOT | Generated AOT simulator UI build passed; three of four interaction tests passed, while the catalog flow could not find Controls after returning from style parameters. | Partial; matched Dev/AOT interaction trace not green. |
| iOS OTA | Signed NextLaunch/Live candidate host harness passes staging, portable bootstrap/mount, health confirmation, and restart fallback. Argent verified a generated OTA simulator app's local TUF delivery and tamper rejection. The `NexaOTAAppRoot` simulator fixture staged a signed ABI 4 PNG candidate through the real Rust FFI; the accessible image rendered and the captured screenshot contained 186,450 magenta pixels. `bash scripts/check-ios-updates.sh` passes the ABI 4 Swift typechecks and real Rust resource/candidate harness. Device archive signing requires an Apple team. | Partial; ABI 4 PNG display is verified; generated safe Live activation, device archive signing, and JPEG/WebP display remain. |
| Android Dev | Generated Dev project builds and JVM tests pass. The post-Phase-5 50-sample save-to-frame p95 was 168.1/190.8/150.4 ms for text/property/function edits (p50 123.3/122.8/101.9 ms), improved from 208.5/206.5/155.6 ms; per-stage breakdown in `phase0/audits/hot-reload-perfetto.md`. API 31 `uiautomator dump` can leave stale XML, so the Property visible check used screenshot OCR in the rerun wrapper. | Partial; all three edits still exceed the 100 ms budget, dominated by the presentation remainder. |
| Android AOT | Generated app builds; Argent verified the long-press action. The scripted accessibility capture returned zero bounds for that target. | Partial; full matched interaction/accessibility trace is unavailable. |
| Android OTA | The real `aarch64-linux-android` `ota-store` Rust FFI archive rebuilt via rust-src; the connected fixture passed 16 portable-store instrumentation tests plus one generated `MainActivity` test for signed NextLaunch staging and tampered-target rejection through JNI/real Rust FFI on `Ajami_Android12`. The generated-host ABI 4 image test then staged a signed PNG candidate, checked image/resource ID agreement and 120×120 decode, waited for the actual Image role and draw, and passed its screenshot magenta-pixel assertion. A generated signed Release AAB built and passed its signature check and maintained artifact verifier; it includes the embedded baseline and portable runtime with no DevRuntime marker. | Partial; signed ABI 4 PNG display is verified; generated safe Live activation, Release matrix coverage beyond arm64, JPEG/WebP display, and cross-mode parity remain. |

The shared ABI 3 portable fixture exercised navigation, state, async `Time.sleep`,
and FastList on both native fixture hosts. Generated OTA roots now stage a
signed TUF candidate after baseline health on both platforms and reject
tampering without candidate mutation. ABI 4 adds selected-artifact-scoped static
image activation; signed PNG display passes in the Android generated-host test
and iOS Simulator OTA-root fixture. The iOS wrapper/resource harness also
passes. JPEG/WebP display, non-image resource types, and update-driven restart
behavior remain unverified. This does not substitute for the six
generated Dev/AOT/OTA matrix cells above.

## Baseline checks and limits

- Toolchains detected: Swift 6.4.2 / Xcode 27.2 and Java 21. An iPhone 18 Pro
  Max simulator and the `Ajami_Android12` emulator are available. No physical
  Android device is attached.
- The initial workspace fast-tier run found a duplicate `Node::kind()`
  implementation plus an untyped empty modifier slice in the contract match;
  both compile blockers were removed. An earlier fast tier passed all 119 test
  binaries with 1,852 passing tests and 1 ignored test. An earlier full tier
  passed 122 test binaries with 1,974 passing tests and 1 ignored test;
  workspace doctests passed. The catalog renderer now emits normalized
  component pages and its generated reference gate passes. Passing the legacy
  session and source-coverage tests does not establish integration of the new
  `ProgramDelta` contract.
- Full-tier native gates passed for generated examples (21 tests), plugin
  builds (15), Swift UI quality (4), iOS C++ map adapters (1), and native UI
  hotpaths (7). The portable renderer prototypes remain outside generated hosts.
- An earlier Android portable gate used the ABI stub because the Android Rust
  standard library was not installed at that time. The current gate below uses
  a separately installed temporary Rust toolchain and the real Rust staticlib.
- At the earlier additive snapshot ABI checkpoint, the fast tier passed 120 test
  binaries: 1,886 passed, 0 failed, 1 ignored, plus workspace doctests. After
  portable session integration, focused tests passed for `nexa-runtime-ffi`
  (18), portable compiler lowering (6), and `nexa-updates` (27). iOS portable
  typecheck and Android portable Kotlin/JNI compilation passed; that Android
  gate used the ABI stub, so it did not verify a linked Rust runtime or device
  behavior.
- After ABI 2 screens/navigation/FastList integration and revision-checked
  state-transfer preparation, the fast tier passed 120 binaries with 1,891
  passed, 0 failed, 1 ignored, plus all workspace doctests. Focused gates also
  passed: `nexa-program` (18), portable compiler lowering (9), component
  primitive source-presence gate (1), iOS portable SDK typecheck and 11-case
  decoder harness, and Android `assembleDebug`/`testDebugUnitTest` (11 JVM
  tests). The full workspace `cargo fmt --all -- --check` and `git diff --check`
  also pass.
- After reserving ABI 3 opcode 14, the fast tier passed 120 binaries with
  1,898 passed, 0 failed, 1 ignored, plus all workspace doctests. Focused
  bytecode/program/VM/FFI tests passed (2/19/6/18). The file-backed install
  store then gained host-floor rechecks, baseline pinning, attempt-bound health
  tokens, signed-policy gating, cross-process locking, and persisted-ledger
  validation; `cargo test --locked -p nexa-updates` passes 34 unit tests and
  four TUF tests. The iOS portable SDK typecheck, Android portable Gradle/JNI
  fixture, and C header syntax check pass. That earlier Android run used the
  ABI stub.
- Existing hot-reload latency and AOT/Dev parity scripts are available. Signed
  local TUF candidate staging now passes through both generated OTA roots, but
  matched AOT/Dev/OTA interactions remain, so the six-target iOS/Android ×
  Dev/AOT/OTA matrix is not green. The earlier five-sample iOS simulator
  measurement was 83.7/83.9/83.9 ms p95 with the optimized CLI; it remains a
  sampled iOS fixture result, not a cross-platform gate. At the earlier
  checkpoint, the 50-sample Android release-CLI save-to-frame p95 was
  234.7/230.9/204.4 ms for text/property/function edits. The post-Phase-5
  rerun (2026-12-14) measured Android p95 168.1/190.8/150.4 ms and, for the
  first time at 50 samples, iOS Simulator p95 98.3/99.9/85.3 ms (both with
  p50 ≈123/123/102 ms on Android and ≈83 ms on iOS); see the per-stage
  breakdown in `phase0/audits/hot-reload-perfetto.md`.
  Removing a redundant root invalidation produced 253.4/229.2/206.7 ms and was
  reverted because it showed no consistent improvement. The <100 ms goal remains
  unmet on all three edit classes. Argent attachment failed; the direct Perfetto
  follow-up is summarized in `phase0/audits/hot-reload-perfetto.md`. These are
  emulator-side timings, not a physical-device result.
- Pure AOT generation is checked against DevRuntime, VM, portable-runtime, and
  OTA content and path markers in generated native trees and zipped release
  artifacts. The gate rejects renamed/empty Android portable-runtime sources,
  Rust runtime libraries, portable program/update assets, and Swift
  `AnyView(...)` construction in generated source. Generated AOT trees and
  synthetic archives pass/reject the expected probes. The separate OTA artifact
  verifier now checks Android AABs and iOS archived apps/exported IPAs for the
  baseline, VM/update-store ABI, and DevRuntime exclusion. Its fixtures cover
  missing and misplaced payloads. It checks package structure and markers, not
  code signing or the cryptographic OTA bundle signature. The AOT exclusion gate
  remains distinct.
- The portable iOS source and runtime-backed host session type-check for the
  iOS Simulator SDK with warnings as errors. A launchable iOS Simulator fixture
  and Android emulator fixture link the real Rust FFI and mount the same ABI 3
  program containing navigation, shared state, async `Time.sleep`, and
  count-based FastList. Argent verified the rendered trees and interactions on
  both devices. These remain fixture hosts. Generated OTA project sources now
  select the embedded portable baseline. A generated iOS OTA simulator host
  links and launches at minimum iOS 16, and the Android OTA generated debug APK
  mounts its baseline. Generated AOT/Dev hosts do not select the portable
  runtime.
- The earlier integrated full tier passed 122 test binaries: 1,983 passed,
  0 failed, and 1 ignored, plus all workspace doctests. This includes the
  compiler-to-`.nxb`-to-FFI test for sync state mutation and async Button effect
  completion, ABI 3 cancellation-safety coverage, native template/UI suites,
  OTA/TUF gates, and ZIP-shaped IPA/AAB fixtures used by release artifact
  scanning. The iOS OTA host harness and Android Compose/JNI/JVM fixture pass;
  the Android gate cross-compiles the real arm64 Rust FFI library and runs 14
  connected instrumentation tests at that checkpoint. The latest Android OTA
  rerun passed 16 portable-store tests plus one generated-root test. `cargo fmt --all -- --check` and
  `git diff --check` pass.
- Native `.nxb` decoder fixtures pass on both platforms. The iOS executable
  harness covers constant and scalar Text, multi-root wrapping, direct state
  binding identity/type checks, unsupported kinds, and digest tampering.
  Android JVM tests cover constant and scalar Text constants/state bindings,
  multi-root wrapping, digest tampering, and excessive render depth. Both parsers cap render depth at 256,
  validate section digests and bounds, and reject unsupported tree shapes.
  The Android session fixture also checks stale binding-key removal when a new
  snapshot replaces the projection. The DTOs now mount through opt-in runtime
  sessions, but this is not generated AOT/Dev host selection or device parity.
- The ABI 2 decoder harnesses additionally cover multiple screen templates,
  valid and invalid NavigationLink destinations, constant and direct-state
  FastList counts, malformed node forms, and live count-binding updates. SwiftUI
  uses a native indexed `List`; Compose uses `LazyColumn(items=count)` with
  stable index keys. Compiler tests execute the button's VM function and verify
  the bound count changes from 3 to 4. The ABI 3 fixtures now exercise the
  combined route/state/async/list scenario on both devices, as described above.
- The compiler now emits the reciprocal state-slot dependency edge required
  by the iOS and Android decoders. The focused compiler lowering gate passes,
  and the Android fixture's checked-in `.nxb` is regenerated and byte-compared
  before the real Rust-linked emulator smoke.
- An iOS Simulator AOT UI run built successfully and executed four tests; three
  passed, including the standalone navigation transition and style-input
  alignment cases. The built-in catalog interaction test could not find the
  Controls tab after returning from style parameters. The paired DevRuntime
  run executed the same four tests and failed earlier while looking for
  controls after scrolling/navigation; it also could not find the detail and
  style entry controls in their respective tests. These runs expose unresolved
  native interaction/accessibility differences. They do not establish parity,
  and the six-target matrix remains blocked by partial OTA content/state
  integration and unresolved Dev/AOT interaction differences.
- The Android DevRuntime parity failure at Lists was traced to `Int32` state
  arriving in DevRuntime as a `Long`, while the native tab primitive wrote an
  `Int`. Replacing the observed slot dropped Compose's state subscription. The
  state-slot update now widens native `Int` writes into an existing `LongSlot`,
  with a JVM regression test. The generated Android Dev host rebuilt, and an
  Argent UI flow confirmed that tapping Lists selects the tab and renders
  “Virtualized list.” The full Android parity script could not start its first
  capture because `uiautomator dump` was killed with exit 137 on the API 31
  emulator; the Argent accessibility tree remained available. Android AOT UI
  captures from the earlier run exposed zero bounds for the long-press target
  through `uiautomator`; Argent reported the target as visible and clickable,
  and a long press incremented the native result to `long=1`. The interaction
  works, but accessibility-tree parity and the full scripted comparison remain
  unresolved.
- A fresh generated Android DevRuntime project now passes `assembleDebug` and
  `testDebugUnitTest`, including Kotlin compilation of the updated typed patch
  paths. The earlier failed compile came from a stale generated parity project;
  regenerating from current sources clears the template/schema mismatch.
- The previous full tier passed all 122 Cargo test binaries: 1,983 passed, 0 failed,
  and 1 ignored, plus all workspace doctests. The generated Android app passed
  its Gradle JVM suite and the connected OTA gate passed 14 instrumentation
  tests at that checkpoint; the latest rerun at that checkpoint passed 15/15.
  The current Android OTA gate passes 16 portable-store tests plus one generated
  root test. `bash
  scripts/check-ios-updates.sh` passed its OTA-enabled/disabled Swift checks,
  generated OTA root typecheck, signed-candidate host harness, and NXRS tests.
  Rust runtime archives were built for iOS device and simulator with the
  installed Rust source tree; the generated iOS OTA simulator host now links
  and launches. Device archive signing still needs an Apple development team.
  These platform gates and the Android latency run are separate runs with their
  own scopes.

- Step 2 final device measurements (2026-12-15): full-feature 50-sample warm
  reload p95 iOS 88.2/92.7/81.4 ms and Android 85.5 ms (text/property/function),
  all under the 100 ms budget, 165/165 presented deltas and zero portable
  fallback. The six-target matrix on simulator/emulator is green (final matrix
  above); physical-device repeats remain external sign-off.

## Frozen implementation interfaces

The contract definitions in [`nexa2.0-interfaces.md`](nexa2.0-interfaces.md)
were frozen before implementation tracks started: shared `ComponentContract`,
sectioned `.nxb` 1.0, sequence-token `ProgramDelta`, fixed-width batched C ABI
and JNI translation, typed state transfer, and signed OTA activation/recovery.
The additive C ABI snapshot/fork contract is now frozen before its Rust and
native adapter implementation: one generation/state-revision-consistent
program and VM-state snapshot, plus a verified candidate runtime handle for
native preparation. It does not claim complete AOT state export or generated
Dev/AOT host selection; the current VM state identity is still `StateId` scoped.
Phase 0's native-rendering exit criterion is met for the portable fixture
architecture: the same ABI 3 `.nxb` containing navigation, shared state,
`Time.sleep`, and count-based FastList loaded through the real Rust FFI and was
exercised in both the SwiftUI Simulator host and Compose emulator host. These
are opt-in fixture hosts; generated OTA apps also stage signed local TUF
candidates and reject tampering, while generated AOT/Dev hosts still do not
select that runtime. This is not full AOT/Dev/OTA parity. The Android release-CLI
warm-reload budget remains unmet: the latest post-Phase-5 50-sample
text/property/function p95 values were 168.1/190.8/150.4 ms (p50
123.3/122.8/101.9 ms), with the presentation remainder dominating the tail.
The post-Phase-5 50-sample iOS Simulator rerun measured p95
98.3/99.9/85.3 ms (p50 ≈83 ms), meeting the 100 ms budget on that host;
per-stage detail is in `phase0/audits/hot-reload-perfetto.md`. Neither result
is a physical-device measurement.
