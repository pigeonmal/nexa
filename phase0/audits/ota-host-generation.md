# OTA native host generation status

## Current generated path

`nexa build --release --mode ota` now has a distinct CLI `BuildMode::Ota` and
passes an internal OTA host mode to project generation. The mode is part of the
project cache identity and cannot be combined with a DevRuntime session.
Project generation compiles the same `.nx` entry source through
`compile_portable`, encodes a bounded `.nxb` v1 baseline before writing the
project plan, and fails closed when the source is outside the portable subset.
`nexa ota {build,verify,publish,rollback}` remains a separate command family
for signed bundle and local channel/TUF repository operations; `nexa update`
continues to update the toolchain.

OTA project plans now select one generated startup root per platform:

- iOS stages the Swift portable bindings, session, update-store wrapper,
  `NexaOTAHostBootstrap`, `NexaOTAAppRoot`, and the baseline in the asset
  catalog. The Xcode project references `NexaRuntime.xcframework`; the release
  helper builds Rust `ota-store` archives for device and simulator and packages
  them with `xcodebuild -create-xcframework`.
- Android stages the Kotlin portable/update-store sources, generated
  `NexaOTAAppRoot`, baseline asset, C/JNI headers and bridges, merged CMake
  target, and ABI-specific Rust `ota-store` archives. The configured OTA ABIs
  are arm64-v8a and x86_64; plugin C++ content is retained when CMake is merged.
- A later pure AOT generation removes the OTA baseline, roots, wrappers, native
  bridge/runtime files, and OTA build references from the generated project.

The generated roots select and render the embedded portable baseline. Host
configuration accepts an OTA channel, trusted Ed25519 keys, and an optional
TUF repository with an embedded trusted root. After the baseline's first native
mount/frame is confirmed, configured roots now make a best-effort background
`stageTufTarget` call through the Swift actor or Android IO dispatcher. Startup
remains offline-capable, and candidates still pass through the shared verifier
and durable store before they can be selected on a later launch. Generated iOS
and Android hosts have now staged a signed Nexa target from local TUF
repositories; both reject post-signing target tampering without creating a
candidate. The Android generated-root test also verifies candidate selection
from the store. Remote transport and cross-process generated-host recovery
remain unverified. ABI 4 now carries static packaged-image resources through
the portable program decoder and resource frame on both runtime paths. Generated
OTA roots install the selected artifact's resource set and pass a scoped
resolver to the image renderer: iOS checks the resource length and SHA-256
before UIKit decode, and Android installs digest-verified resources in an
artifact-specific directory before Compose decode. This covers the portable
static `Image` subset for PNG, JPEG, and WebP assets with default options; other
resource kinds and broader image options are not implemented. The latest native
gates have not been rerun after these ABI 4 changes, and generated OTA image
display has not been confirmed on a simulator or device. The runtime currently
grants only the built-in `Time.sleep` capability.

## Evidence and limits

- Project-generation tests cover the OTA baseline and roots on both platforms,
  native runtime references, and removal of OTA content during AOT regeneration.
- `bash scripts/check-ios-updates.sh` passes the signed host harness for
  NextLaunch selection, mount/health confirmation, failed-mount and restart
  fallback, and safe Live preparation/commit/health. It type-checks the
  generated OTA root and portable/update sources against the iOS 16 simulator
  target. A generated Release simulator app linked and launched via Argent,
  rendering its embedded baseline. Its generated OTA app then staged a valid
  signed local TUF target for NextLaunch; a tampered target left the embedded
  baseline selected and no candidate recorded. This run predates ABI 4 image
  support; latest native gates and generated OTA image display remain
  unverified.
- `NEXA_ANDROID_DEVICE_SMOKE=1 NEXA_ANDROID_INSTALL_FIXTURE=1 bash
  scripts/check-android-portable.sh` passed the real-Rust OTA fixture flow with
  16/16 connected portable-store instrumentation tests, Gradle/JVM tests, JNI linking, and
  installation on Ajami_Android12/API 31. Argent confirmed the fixture's
  rendered baseline UI. Separately, a generated Android OTA Release AAB built
  and passed the signing check; it contains the embedded baseline and Rust
  runtime for arm64-v8a/x86_64 without a DevRuntime marker. Its generated Debug
  APK installed and mounted the baseline in Argent. A generated-root
  instrumentation test stages a signed local TUF target after mount and rejects
  a tampered target without recording a candidate.
- The iOS device archive stops at Xcode code signing because no Apple development
  team is configured. The simulator binary links successfully, but no signed
  iOS device artifact has been produced.
- `scripts/verify-release-artifacts.py` now has an OTA mode and runs on signed
  Android AABs and on iOS archived `.app` bundles plus exported IPAs. Fixtures
  cover valid packages and missing baseline/store/ABI, DevRuntime markers, and
  OTA content inside a pure-AOT artifact. It verifies package structure and
  markers; iOS code signing and the artifact's cryptographic bundle signature
  remain separate checks.
- No six-target iOS/Android × Dev/AOT/OTA parity run has passed. Existing
  Dev/AOT interaction failures remain documented in the Phase 0 ledger.

## Remaining integration work

1. Exercise staged NextLaunch selection across a fresh process and verify crash
   recovery in both generated hosts; Android currently confirms candidate
   selection from the store in its generated-root instrumentation test. The
   existing iOS/Android host tests stage valid signed targets from local TUF
   repositories and reject target tampering. Remote transport and remote
   candidate selection/recovery remain unverified. Preserve no-network startup,
   verify-before-activation,
   private durable staging, restart-safe `baseline` → `last-known-good` →
   `candidate` recovery, default `NextLaunch`, and health-confirmed `Live`
   activation.
2. Rerun the latest iOS and Android native gates and verify ABI 4 image display
   in generated OTA apps on simulators or devices. The current portable resource
   subset is limited to default static PNG, JPEG, and WebP images. Full resource
   type coverage and generated image display remain unverified; keep extraction,
   digest checks, artifact-scoped ownership, cleanup, and candidate-to-baseline
   rollback fail-closed and covered as this support expands.
3. Keep the OTA artifact verifier in both release paths and extend it whenever
   host packaging changes. Separately keep the pure AOT artifact gate strict
   enough to reject all VM/OTA/dev code. Produce a signed iOS device archive
   under an Apple team.
4. Exercise generated OTA apps beyond baseline startup: state, navigation,
   native lists, Button actions, static image display, signed staging,
   NextLaunch recovery, and safe Live rollback. Full generated behavior parity
   across Dev, AOT, and OTA on iOS and Android has not passed the six-target
   parity gate.
5. Continue the Android and iOS warm hot-reload work. The latest Android
   50-sample save-to-frame p95 was 208.5/206.5/155.6 ms for text/property/
   function edits; compile p95 was 27.4/31.2/16.9 ms and delivery-to-frame p95
   was 129.6/124.7/63.8 ms. At an earlier checkpoint, removing the redundant
   root invalidation produced 253.4/229.2/206.7 ms and was reverted. Argent
   Perfetto attachment failed on the API 31 emulator; a manual Perfetto capture
   found isolated draw/buffer waits but did not identify a source-owned hotspot
   ([trace analysis](hot-reload-perfetto.md)). Delivery/presentation remains
   the measured tail. Both
   results exceed the 100 ms goal, and the earlier iOS sample used only five
   observations.

The shared interface freeze remains in
[`nexa2.0-interfaces.md`](../../docs/architecture/nexa2.0-interfaces.md):
`ComponentContract`, `.nxb` v1, the C ABI/JNI boundary, and `ProgramDelta` are
not changed by this host-generation work.
