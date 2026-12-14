# Phase 5: typed hot-reload migration audit

## Current state

The portable hot-reload path now runs through compiler output, the CLI watcher,
and the Rust dev server for negotiated typed clients. The watcher lowers from
the already-typed `Compilation.module`, installs a revision-0 `.nxb` baseline
for supported programs, and derives subsequent `ProgramDelta`s using a separate
patch sequence. It retains the latest Dev IR for legacy clients. Legacy source
changes refresh the portable baseline; typed changes publish a candidate
delta. If a change cannot be represented, the typed client receives
`RebuildRequired` and disconnects while a later legacy reconnect can receive
the latest Dev IR.

This does not complete Phase 5. The generated iOS and Android DevRuntime hosts
still advertise only Dev IR and decode only Dev IR frames. iOS now has an
opt-in authenticated typed WebSocket client and SwiftUI root; it stages NXPF
baselines until mount confirmation and applies NXPD candidates through the
portable session. Android has a transactional NXPF/NXPD receiver that stages
baseline and delta candidates until explicit host confirmation. Both are
fixture/opt-in paths: neither generated host packages or selects the portable
runtime. The iOS typed socket has not been exercised in a generated app.

## Evidence and gate status

- `DevProjectCompiler` retains the typed portable compilation alongside its
  Dev IR output and can lower declarations without reparsing source
  ([`project.rs`](../../crates/nexa-cli/src/project.rs)). The initial baseline
  is installed after the dev server binds and before the host launches
  ([`commands.rs`](../../crates/nexa-cli/src/commands.rs)).
- The watcher chooses the typed delta or legacy baseline-refresh path per
  target ([`dev_watch.rs`](../../crates/nexa-cli/src/commands/dev_watch.rs)).
  Portable diffing validates the candidate and compares canonical program
  bytes before the server advances its retained baseline
  ([`nexa-program`](../../crates/nexa-program/src/lib.rs)).
- The protocol defines `UpdateFormat::ProgramDeltaV1`, typed Hello/Welcome
  negotiation, and bounded `NXPF` baseline frames. The server validates and
  retains each target baseline, publishes only to typed clients, and rejects
  mixed legacy/typed sessions ([`nexa-dev-server`](../../crates/nexa-dev-server/src/lib.rs)).
- Generated iOS and Android DevRuntime clients still send Hello without
  `program_delta_v1` and accept only Dev IR frames
  ([iOS protocol](../../runtime/ios/NexaDevProtocol.swift),
  [Android protocol](../../runtime/android/NexaDevProtocol.kt)).
- The opt-in iOS connection sends typed Hello, receives bounded NXPF/NXPD
  frames, and acknowledges revisions
  ([connection](../../runtime/ios/portable/NexaPortableDevConnection.swift)).
  Its receiver stages full baselines until the host confirms mounting, and
  rolls back failed candidates
  ([receiver](../../runtime/ios/portable/NexaPortableDevProgramReceiver.swift)).
- The additive `nexa_runtime_load_program_at_revision_v1` seeds Rust's patch
  sequence from NXPF, preserving the existing revision-0 load entry point. Its
  Rust tests and Swift wrapper/typecheck pass. Android JNI now calls the same
  entry point and has an emulator test for a nonzero `UInt64` baseline.
- Android's emulator fixture links the real Rust FFI and tests exact
  high-bit `u64` baseline revisions, invalid baseline/delta preservation,
  pending-candidate blocking, confirmation, and rollback. iOS has a 12-check
  Swift harness for frame decoding, mount-confirmed acknowledgements, and
  baseline/delta commit or rollback. The shared iOS/Android fixture program
  covers two screens, state, async `Time.sleep`, and FastList.
- Neither platform's generated development host packages the portable root or
  links the receiver into its app lifecycle.
- Focused gates passed: CLI portable watcher tests **3/3**, dev server session
  tests **18/18**, CLI DevRuntime command tests **40/40**, protocol message
  tests **14/14**, runtime FFI tests **23/23**, iOS portable check **12/12**,
  and Android emulator smoke **8 instrumentation tests** plus Gradle unit
  tests. These establish typed watcher/server paths and fixture/opt-in native
  adapters; generated-host hot reload and cross-mode parity remain unverified.

## Remaining work

1. Package/link the portable runtime and opt-in root into generated hosts, then
   mount the native tree before advertising `program_delta_v1`.
2. Add live WebSocket-to-mounted-session integration tests on each platform,
   including malformed frame rejection, reconnect, resync, rebuild-required,
   and state preservation.
3. Compare the same action and state traces through legacy DevRuntime and
   portable sessions; preserve focus and navigation where identities remain
   compatible.
4. Measure warm reload end to end through first presented frame on both
   platforms. The current sampled iOS CLI-only benchmark does not include
   transport, VM verification, native preparation, or presentation; Android
   has no p95 result yet.
