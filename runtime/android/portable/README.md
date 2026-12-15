# Android portable renderer prototype

This vertical slice mounts a typed `NexaPortableAppProgram` containing screens
and recursive nodes: text, column, row, button, branch, navigation,
ABI 4 packaged images, and a virtualized keyed list. `NexaPortableAppHost` uses
Compose Navigation's native back stack, dispatches screen appear/disappear
hooks and app active/inactive/background hooks, and renders native `Scaffold`,
`TopAppBar`, `Text`, `Button`, `Image`, `Column`, `Row`, and `LazyColumn`
primitives. `NexaPortableNativePrimitives`
provides the concrete Android implementations corresponding to the Swift
portable primitive surface. Dynamic text reads a typed
`NexaBindingKey` from `NexaPortableBindingState`; updates arrive as
`NexaPortableUpdate` values from the JNI adapter and publish in one Compose
snapshot transaction.

`LazyColumn.items` uses the portable `itemKey` as the Compose item key, and
recursive child nodes use stable node ids with Compose `key`. Navigation and
button events call typed destination/function callbacks supplied by the host.
This keeps list virtualization and input handling native and does not add a
Dev-only widget set.

## Integration boundary

- `NexaPortableBindings` passes direct `.nxb` bytes to the Rust FFI for full
  decode/verification/load, reads program metadata and app identity, and
  invokes zero-argument verified functions with typed results. It also passes
  NXPD updates to the transactional Rust applier and reads the separate patch
  revision. The additive snapshot adapter copies the canonical `.nxb` and an
  `NXVS` v1 typed VM state snapshot under one generation/state-revision check.
  The NXVS decoder checks its header, sorted unique state IDs, type
  fingerprints, the v1 tag allowlist (which excludes F32), lengths, UTF-8, and
  trailing bytes. JNI validates direct buffer bounds/alignment and contains
  Java/native exceptions. `NexaPortableRuntimeSession.activateLive` forks an
  explicitly owned candidate, decodes it before swapping its handle, tree, and
  binding projection in one main-thread snapshot transaction. It retains the
  previous runtime as the in-memory last-known-good until explicit health
  confirmation or rollback.
- `NexaPortableRuntimeSession` now opens an already verified runtime from one
  consistent snapshot and transfers handle ownership only after decoding
  succeeds. `NexaPortableRuntimeHost` mounts the decoded app through the
  existing Compose host, invokes VM actions off the UI thread, and publishes
  the refreshed tree and binding projection in one Compose snapshot. This is
  an opt-in portable host adapter; generated AOT and DevRuntime project hosts
  do not select it yet. The bounded `.nxb` v1 decoder supports runtime ABIs 1–7
  and maps the current subset into `Text`, default `Button`, `Column`, `Row`,
  zero-spacing `Stack`, screen declarations, navigation links, visibility
  branches, count-based `FastList`, and ABI 4 packaged `Image`. Image nodes
  require a constant string `resource-*` key, direct Bool fit value (`false`
  for Fit, `true` for Fill), and constant string accessibility description;
  they reject children, bindings,
  functions, and non-packaged sources. Only PNG, JPEG, and WebP packaged assets
  with no placeholder, loading indicator, or shared-element
  transition are supported. ABI 7 nodes may carry a trailing style constant
  (section-2 tag 10) applied in canonical order, and `Text` may use the
  interpolated-localization shape (key constant first, binding args after).
  It seeds direct scalar bindings with typed values
  and fallback formatting. Button labels remain String-only. Unsupported
  shapes fail before the DTO is constructed; the full component contract is
  not yet covered. `decodedProgramSnapshot` combines the consistent Rust
  snapshot copy with this decoder and returns either the typed DTO or a
  structured runtime/invalid-program result.
- `NexaPortableAppBootstrap.openProgram` is the initial host-loading path. It
  creates an owned Rust runtime, registers the host-owned `Time.sleep` grant
  before loading, asks Rust to verify the bounded `.nxb`, then opens and decodes
  the session. Any failed load, decode, or cancellation destroys an untransferred
  runtime handle. The Android instrumentation fixture loads the checked ABI 3
  `.nxb` emitted from `portable-counter.nx` through the real Rust FFI and mounts
  `NexaPortableAppHost` in Compose. This single two-screen sample combines
  `NavigationStack`/`NavigationLink`, shared mutable `count` state, built-in
  `Text` and `Button` controls, a `Time.sleep` async Button callback, and a
  count-based `FastList` driven by mutable `rowCount`. Generated AOT and
  DevRuntime hosts remain unwired to this typed portable renderer. The
  instrumentation tests cover native loading and stateful actions, receiver
  baseline/delta confirmation and rollback, and async task completion. Set
  `NEXA_ANDROID_INSTALL_FIXTURE=1` with the gate to install the fixture app.
  On `emulator-5554`, Argent observed the mounted Home tree with count `0` and
  four list rows, tapped Increment to show `1`, opened Details with the shared
  count still `1`, incremented there to `2`, returned Home with `2`, and tapped
  Add row to show a fifth accessible row. Argent also tapped `Wait 20ms`
  without an app failure; task completion is asserted by instrumentation since
  that callback has no visible completion state.
- `NexaPortableWireFrame` bounds and decodes the typed development transport
  envelopes. `NXPF` baseline revision is carried through
  `NexaPortableAppBootstrap.openBaseline` into the revision-aware Rust load
  entry point; `NXPD` remains an opaque candidate until Rust verifies it during
  activation. The generated DevRuntime host does not yet negotiate this typed
  transport or mount the portable session.
- `NexaPortableDevConnection` is a separate binary WebSocket client. Its Hello
  advertises only `program_delta_v1`; callers pass the generated host's protocol
  and Dev IR format versions. It rejects a Welcome with mismatched versions or
  update format, decodes `NXPF`/`NXPD` frames, and stages them through
  `NexaPortableDevReceiver`. Rejected frames request a fresh full baseline.
  The receive loop waits for each candidate's mount decision before consuming
  another program frame, so it cannot overrun the receiver's single pending
  slot.
- `NexaPortableDevHost` renders `presentedSession` and confirms the candidate
  after Compose draws its content. Only then does the connection commit and send
  `Acknowledge`; when the server enables the frame fence, it sends a separate
  `FramePresented` event for that same draw. Staging and ACK therefore do not
  stand in for a presented frame. The adapter is available to generated hosts,
  but CLI-generated Activities do not yet select it.
- `NexaPortableUpdateStore` wraps the optional `NexaUpdateStore` v1 ABI in a
  separate owner from the portable VM. Its config accepts host-supplied keys and
  capability grants, and its C++ JNI adapter validates direct-buffer slices,
  contains exceptions, and preserves the ABI's two-output size-query behavior.
  The connected fixture tests generate deterministic signed candidates from the
  portable `.nx` fixture with a test-only seed. Instrumentation covers
  NextLaunch selection/copy, Rust program load before health confirmation,
  unresolved-candidate fallback to last-known-good or baseline, the Compose
  first-frame health callback, and safe Live defer/prepare/commit/health. JVM
  tests cover NXRS bounds, ordering, uniqueness, and SHA-256 digests. The
  generated Dev/AOT hosts still do not select this store or portable runtime.
- `NexaPortableAppBootstrap.openSelected` composes those store and VM seams for
  startup. It copies only the ledger-selected program, validates its NXRS
  resource frame, installs those bytes under an artifact-digest-owned private
  directory, then asks Rust to verify the `.nxb` before opening the Compose
  session. The startup session carries the selected resource resolver into the
  Compose tree; fallback selects the prior slot's separate resource set. A VM
  load/decode failure reports candidate or last-known-good failure and retries
  the next retained position, with a three-attempt bound.
  `NexaPortableStartupSession.confirmMounted` is deliberately explicit: the
  Compose root calls it after its first successful mount. Loading or decoding
  alone never marks a candidate healthy. The generated OTA root opens the store
  with host-owned keys/capabilities and connects confirmation to the mounted
  baseline. The portable `Image` host resolves the selected `resource-*` bytes
  and renders bounded PNG, JPEG, or WebP bitmaps; missing, corrupt, unsupported,
  or oversized image data produces an accessible empty surface. An image-bearing
  OTA candidate has not yet been exercised end to end through a generated
  project. Generated AOT and DevRuntime hosts still do not select this store or
  portable runtime.
- The component mapping should be generated from
  `nexa_ir::ui_semantics::component_contract`; these handwritten node variants
  are only the first supported contract subset.
- Generated hosts still need to select the adapter and map the full component
  contract. For supported direct render bindings, the decoded DTO includes an
  initial typed value batch and a StateId to
  node/binding-key map for subsequent updates. The snapshot itself does not
  include mounted-instance or collection-item keys, does not evaluate composed
  binding expressions, and is not the AOT state-export format. Invocation
  currently uses the FFI's no-capability host for synchronous invocation.
  ABI 3 task calls expose typed start/poll/resume/cancel, and the session
  services the trusted `Time.sleep` effect on a worker dispatcher for the
  supported async Button callback. Broader async UI actions and lifecycle
  callbacks remain unsupported. The existing DevRuntime is unchanged.
- AOT and portable adapters still need to converge on generated components and
  the same native primitive implementations in the shared parity phase.

Run `scripts/check-android-portable.sh` to compile the Kotlin renderer and JNI
adapter with Gradle/Compose and the Android NDK. It regenerates and compares the
checked-in counter `.nxb` using the `emit_android_portable_fixture` compiler
example. If the Android Rust target std is missing, the script builds it from
installed `rust-src`; otherwise it uses
the target std directly. The optional `NEXA_ANDROID_DEVICE_SMOKE=1` gate links
the real Rust FFI static library for arm64 and runs on the `Ajami_Android12`
emulator. A previous combined run used
`NEXA_ANDROID_DEVICE_SMOKE=1 NEXA_ANDROID_INSTALL_FIXTURE=1` and passed its eight
instrumentation tests against that real FFI build, plus the Gradle unit tests;
the install flag leaves the fixture app available for Argent checks. The gate
covers runtime ownership, malformed-program rejection and cleanup, then full
`.nxb` verification, snapshot decode, stateful Button invocation and binding
refresh. The gate pins Gradle 9.4.1, Android API 37, Android Gradle Plugin
9.2.1, Kotlin / Compose compiler 2.4.20, Compose BOM 2026.09.00, NDK
28.2.13676358, and CMake 3.22.1.

After the ABI 4 image change, `testDebugUnitTest` and
`compileDebugAndroidTestKotlin` passed using an already-built real arm64 Rust
FFI archive. The latest connected gate generated and verified OTA/TUF fixtures,
then failed before Gradle or device tests while rebuilding
`libnexa_runtime_ffi.a` because the host filesystem ran out of space. No
connected image-rendering test has run after the ABI 4 change.

The C ABI and JNI wrappers now load/verify `.nxb`, report program metadata,
copy app identity, invoke zero-argument bytecode functions, return consistent
program/state snapshots, and can prepare a verified ProgramDelta candidate
without changing the active runtime. The generated OTA root and shared store
provide durable NextLaunch staging and three-tier recovery. This portable
renderer still needs full component-contract dispatch, binding-expression
evaluation, broader async UI/lifecycle integration, and generated DevRuntime
integration. No JSON bridge is used or required by this renderer.

## Content catalogs (OTA resources)

Section-7 descriptors may carry bounded JSON content catalogs beside images:
strings (`application/x-nexa-strings+json`:
`{"format":1,"kind":"strings","locale":..,"entries":{..}}`) and theme tokens
(`application/x-nexa-theme+json`:
`{"format":1,"kind":"theme","name":..,"tokens":{..}}`). Caps mirror
`nexa-program`: 1 MiB per catalog, 8192 entries, 256-byte keys, 4096-byte
values. `NexaPortableAppBootstrap.openSelected` requires the NXRS frame to
match the section-7 descriptors exactly (ids, lengths, SHA-256) and parses
catalogs on IO before install; any malformed, duplicate-key, oversized, or
wrong-kind catalog rejects the candidate and the prior slot's resource set is
untouched. Parsed catalogs are exposed artifact-scoped on
`NexaPortableStartupSession.contentCatalogs`. Template-level consumption
(localized `Text` keys) has no seam yet and remains future work.

## AOT state handoff boundary

`NexaAotStateHandoffPreflight` accepts an explicit full-identity NXAH input
model and rejects invalid context, cross-app or duplicate identities, bad
fingerprints, and oversized recursive values before encoding. It does not
encode or import NXAH. Generated AOT Compose hosts do not yet emit mounted
instance or keyed-collection identities, and the portable candidate schema
still carries StateId-only slots. The native exporter, candidate schema adapter,
and atomic native-tree/state activation transaction remain blocked. Do not
derive handoff identities from the narrower NXVS snapshot.
