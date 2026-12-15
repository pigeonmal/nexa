# iOS portable runtime

This vertical slice checks two Phase 0 shapes against the frozen interfaces:

- `NexaPortableBindingStore` batches typed Swift values into one C ABI call,
  copies UTF-8/byte payloads into a call-scoped arena, and publishes observable
  state only after Rust returns success. The store is `MainActor` isolated.
- `NexaPortableAppHost` mounts typed screen declarations in `NavigationStack`,
  dispatches screen visibility hooks, and uses route IDs as native navigation
  identity. Nodes include typed navigation links and keyed virtualized lists.
- `NexaPortableNodeHost` renders recursive nodes through `@ViewBuilder`; list
  rows retain their concrete view type and stable item IDs. These paths contain
  no `AnyView`.

Type-check the prototype with:

```sh
bash scripts/check-ios-portable.sh
```

`NexaPortableRuntimeSession` now connects an already loaded Rust runtime to
`NexaPortableAppHost`: it decodes a consistent `.nxb`/state snapshot, seeds
observable bindings before mounting, dispatches zero-argument VM functions, and
publishes the refreshed tree and binding projection together. Its explicit
`activateLive(delta:)` path validates an isolated ProgramDelta candidate before
swapping it and retains the prior runtime until the host confirms health or
rolls back. The original in-memory app host remains useful as a fixture. The
iOS binding module loads `.nxb` bytes only after Rust verification and applies
bounded ProgramDelta frames; the Rust runtime verifies the full candidate and
transfers values for stable state IDs with unchanged types, then advances
generation separately from patch revision.

`NexaPortableRuntimeBootstrap.open(program:generation:revision:)` creates the
initial Rust runtime, registers the host-owned `Time.sleep` grant before load,
asks the Rust loader to verify and activate a bounded `.nxb`, then opens a render session.
The runtime is released on registration, load, or native-decoder failure. The
loader's checks cover `.nxb` structure, section digests, indexes, and bytecode;
they do not authenticate a downloaded OTA bundle. Update bytes must come from
the `nexa-updates` signature/TUF store path. The generated OTA root wires that
store for baseline selection and configured post-mount target staging; signed
Nexa candidate delivery through a generated host remains unverified. An in-app
baseline can rely on the app's native signature.

`NexaPortableDevConnection` is an opt-in typed development socket client. It
negotiates `program_delta_v1`, decodes bounded NXPF/NXPD binary frames, stages
full baselines separately from the active session, and sends revision
acknowledgements only after the candidate native generation mounts and the
receiver commits it. An NXPF revision seeds the additive
`nexa_runtime_load_program_at_revision_v1` entry point; the original
`nexa_runtime_load_program_v1` remains the revision-zero compatibility API.
`NexaPortableDevRuntimeRoot` confirms a staged baseline or live delta after the
candidate generation has mounted, retaining the prior runtime for rollback
until then. `scripts/check-ios-portable.sh` typechecks the iOS sources, validates
the fixture NXPD sequence tokens, and runs an integration harness against the
Rust FFI runtime. Its deterministic socket checks the frozen hello/welcome
exchange, prepared NXPF/NXPD session candidates, confirmation ACKs, and rollback
to the last known good runtime without an ACK for the rejected candidate. The
launchable fixture also exposes a button to run that harness in the app after
building it with `scripts/build-ios-portable-fixture.sh`.

## Launchable iOS Simulator fixture

`fixture/PortableFixtureApp.swift` is a standalone SwiftUI app that links the
Rust static library, loads the checked `portable-counter.nxb`, and mounts it
through `NexaPortableRuntimeHost`. The fixture exercises two-screen native
navigation, shared mutable count state, the host-owned `Time.sleep` async action,
and a state-backed virtualized list. Its fixture-only VM revision label makes
async state commits observable during simulator checks.

Build it with:

```sh
rustup target add aarch64-apple-ios-sim
bash scripts/build-ios-portable-fixture.sh
```

The app bundle is written to
`target/ios-portable-fixture/NexaPortableFixture.app` by default, or under
`$CARGO_TARGET_DIR/ios-portable-fixture/` when that variable is set. It uses
bundle ID `dev.nexa.portable.fixture`. It is a test fixture for native
Rust-backed mounting; generated AOT/Dev host selection and production OTA
integration remain separate and are not proven by this app.

The generated DevRuntime project pipeline still selects the legacy Dev IR root
and does not package/link the Rust FFI library or portable files. The OTA root
does select this portable session for its embedded baseline. The portable
development receiver remains a compilable adapter, not a generated DevRuntime
integration or a verified device hot-reload path.

## AOT state handoff boundary

`NexaAotStateHandoffPreflight` accepts only an explicit host-provided NXAH input
model and checks the frozen v1 context, full identities, fingerprints, duplicate
slots, and recursive value bounds before an encoder is called. It does not
encode or import NXAH. Generated AOT views still expose ordinary SwiftUI state
without exporter adapters for mounted-instance and keyed-collection identity;
the portable VM schema also lacks those fields. Candidate `.nxb` state schema
projection and one native-tree/state activation transaction therefore remain
blocked. The StateId-only NXVS snapshot must not be used to manufacture NXAH
identities. The separate generated OTA root selects and health-checks the
portable baseline, then can stage a configured TUF target; generated signed
candidate delivery remains unverified.
`NexaPortableProgramDecoder` validates copied `.nxb` v1 sections and the NXVS
snapshot, then reconstructs supported ABI 1–7 templates into an in-memory
native app tree. It handles scalar Text, default Button labels/actions,
Column/Row/Stack, navigation links, visibility branches, count-based
virtualized lists, and ABI 4 static packaged images. ABI 7 nodes may carry a
trailing style constant (section-2 tag 10) applied in canonical order, and
`Text` may use the interpolated-localization shape (key constant first,
binding args after). Image kind 6 requires
constant resource-key and accessibility strings, a direct constant fit Bool,
no children, bindings, or functions, and a matching section-7 image descriptor.
The node retains the descriptor length and SHA-256 for resolver matching.
Unsupported component shapes fail before tree construction. The result
includes initial typed values and a StateId to node/binding-key map for direct
rendered bindings.

Generated OTA startup installs the selected slot's verified resource frame as
an immutable app-private set and passes its resolver with that mounted runtime.
The iOS image host resolves only within that set, checks the descriptor length
and SHA-256, decodes with UIKit, and renders a neutral surface for missing or
undecodable data. It does not search another slot. The iOS OTA fixture now adds
a packaged PNG image; candidate-harness assertions cover selection-bound
resolution, descriptor mismatch, and fallback resource pruning, but have not
been run after the latest edits. Image display in a generated OTA app has not
been verified on a simulator or device.

Latest verification status: `swiftc -parse` over the changed Swift sources,
the nested fixture's `cargo fmt --check`, and `git diff --check` passed. The
portable gate last passed before the latest descriptor length/SHA matching and
candidate rollback fixture edits. The OTA Swift gate was not rerun after those
edits because the host could not create its Swift SDK module cache due to low
disk space. The generated simulator image check is also unrun. The earlier
Argent smoke run used an empty-resource baseline before ABI 4 image support.
The binding wrapper exposes `decodedProgramSnapshot()` to combine the
generation-consistent copy and DTO decode while keeping native decode failures
separate from Rust FFI status failures.
The session also exposes ABI 3 task start/poll/resume/cancel, dispatches the
supported no-handle Main-executor Button callback async-first with synchronous
fallback, and services the trusted `Time.sleep` effect without blocking
`MainActor`. Other async actions and lifecycle dispatch remain unsupported.
This is an opt-in portable host adapter; generated AOT and DevRuntime project
hosts do not select it yet. The decoder still maps only a narrow component
subset. Generated OTA hosts select the embedded baseline and use the durable
update store, but signed candidate delivery through a generated app, resource
display in a generated app, full component coverage, and AOT state export/import
remain unverified or unsupported.
