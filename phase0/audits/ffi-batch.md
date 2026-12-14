# Phase 0 batched FFI audit

## Result

The Phase 0 prototype proves the basic C ABI shape: fixed-width tagged values,
bounded batches, copying borrowed payloads, and all-or-nothing commit. It is a
reduced harness and does not implement the frozen interface in full. The
production `nexa-runtime-ffi` path now implements the important Rust-side
contract, while Android's production JNI bridge has a separate bounded wire
decoder. Cross-language batch execution and its performance target remain
unverified.

## Prototype coverage

[`phase0/ffi-batch/README.md`](../ffi-batch/README.md) records the reduced
prototype and its gates. [`src/lib.rs`](../ffi-batch/src/lib.rs) limits the
batch to 4,096 records and 1 MiB of variable bytes, validates the explicit
value tag and UTF-8, copies borrowed strings/bytes, checks the generation, and
builds a replacement map before commit. Its C entry points catch Rust unwinds
and return `NEXA_FFI_PANIC`. Four Rust tests pass, including stale generation,
invalid UTF-8, and a bad later record leaving the map unchanged.

The prototype has narrower semantics than interface v1: it does not register
typed binding descriptors, reject duplicate IDs or wrong binding types, or
validate reserved bytes. It copies and decodes input before checking the
generation. The Swift sample
[`NexaBatchAdapter.swift`](../ffi-batch/swift/NexaBatchAdapter.swift) now sends
an array of UTF-8 updates in one C call, with all `Data` buffers kept alive
through the call. Typechecking does not exercise a Rust-linked call. The
prototype Android codec and
[`NexaBatchJni.cpp`](../ffi-batch/android/NexaBatchJni.cpp) now use bounded
24-byte records with payload offsets; JNI validates the table and all payload
ranges, copies variable data, then calls the C ABI once. A late malformed entry
is rejected before Rust sees the batch, preserving all-or-nothing behavior.
The Kotlin encoder and JNI code have not been compiled or run here, so this is
source-level coverage only and not evidence for production parity.

## Production comparison

The frozen contract in
[`nexa2.0-interfaces.md`](../../docs/architecture/nexa2.0-interfaces.md)
specifies fixed-width tagged values, 4,096 updates, 1 MiB of variable data,
atomic commit, copied slices, UI-thread mutation, and a bounded direct-buffer
JNI adapter.

- Rust's production `nexa_runtime_apply_binding_updates_v1` checks count and
  record alignment, then validates generation, reserved bytes, duplicate
  keys, registered schema membership, nullable/type compatibility, UTF-8,
  and aggregate byte bounds before replacing the values map. A copied candidate
  map prevents partial commit if allocation unwinds. The C header documents
  borrowed pointer lifetimes. `status_boundary` maps Rust unwinds to a status.
- The Android JNI `nativeApplyBatch` checks direct-buffer capacity/address,
  record/variable-byte bounds, alignment, checked size arithmetic and each
  record's offset/length before marshaling into owned native records. It catches
  C++ exceptions, clears pending JNI exceptions, and calls the same Rust ABI;
  Rust then copies accepted payloads before commit. Kotlin marshaling and native
  application run on `Dispatchers.Main.immediate`.
- The iOS `NexaPortableBindingStore` calls the same C ABI on its `MainActor`
  path, with UTF-8 bytes held for the duration of the call. Rust owns the copied
  values after return.

The production C ABI tests exercise valid batches, copied text, late type
failure, stale generation, invalid UTF-8, count overflow, duplicate and unknown
bindings, panic containment, and revision-seeded baseline loading. The latest
`nexa-runtime-ffi` suite passed **23 tests**. Android instrumentation links the
real arm64 Rust library, loads the same ABI 3 `.nxb` used by the iOS fixture,
mounts Compose UI, and verifies state changes from VM actions. It also checks
the transactional typed receiver, high-bit `u64` baseline revision round-trip,
invalid baseline/delta preservation, and rollback. This exercises the rendered
update path, but does not benchmark batch sizes or fully isolate malformed
direct-buffer record cases.

## Remaining verification

- Measure Rust↔Swift and Rust↔JNI calls at 1, 8, 64, and 256 updates, including
  fixed-record and variable-payload copy costs. No batch throughput or latency
  numbers exist, so the batched-FFI and `<100 ms` warm-reload performance goals
  are not established.
- Add explicit Rust-linked Android and iOS instrumentation cases for valid,
  malformed, misaligned, oversized, and stale-generation direct-buffer
  batches; verify malformed late entries leave VM and native UI state unchanged.
- Resolve the host-commit boundary: Kotlin currently commits the Rust batch
  before calling `sink.applyBatch`. A sink exception returns `SinkFailed` after
  Rust state changed; the host must resnapshot/reconcile or prepare the sink
  update before reporting the transaction as visible.
- The Rust ABI relies on callers to supply readable pointers for the duration
  of a call; no portable FFI can safely probe arbitrary invalid addresses. The
  contract documents that precondition, while JNI validates all ranges it
  derives from the direct buffer.

## Gates run

- `cargo test --manifest-path phase0/ffi-batch/Cargo.toml` — passed, 4 tests;
  emits dead-code warnings because the harness stores values without exposing
  a readback API.
- `swiftc -typecheck -I phase0/ffi-batch/include phase0/ffi-batch/swift/NexaBatchAdapter.swift`
  — passed; typecheck only, no linked runtime call. `kotlinc` and JNI headers
  were unavailable, so Android compile/smoke checks could not be run.
- Parent-run `cargo test --locked -p nexa-runtime-ffi` — passed, 23 tests.
