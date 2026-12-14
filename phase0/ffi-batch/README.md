# Batched FFI prototype

This reduced prototype tests the Phase 0 boundary shape. It is not linked into
Nexa apps. The fixed-width C ABI is in `include/nexa_runtime_ffi.h`; Rust copies
all accepted byte slices before atomically applying the batch. No borrowed
pointer is retained. The API validates the batch limit, value tag, UTF-8,
generation, and handle, and maps panics to `NEXA_FFI_PANIC`.

The Swift adapter uses one C call for a bounded array of UTF-8 updates and
keeps every payload alive through that call. The Android codec and JNI adapter
use a 24-byte little-endian record table followed by a bounded payload area;
JNI validates every range, copies variable payloads into native-owned storage,
then invokes the C ABI once. A malformed record rejects the whole batch before
the C call. The frozen interface and current production coverage are audited in
[`../audits/ffi-batch.md`](../audits/ffi-batch.md).

Run the prototype gates with:

```sh
python3 scripts/cargo-safe.py test --manifest-path phase0/ffi-batch/Cargo.toml
swiftc -typecheck -I phase0/ffi-batch/include phase0/ffi-batch/swift/NexaBatchAdapter.swift
```

The prototype Rust tests cover valid batch application, stale generations,
malformed UTF-8, and rejection of a bad later update without partial commit.
Swift typechecking covers the batch adapter signature and pointer-lifetime
scopes only; it does not link or execute Rust. Kotlin encoding and JNI parsing
have not been compiled or run in this environment.
The production C ABI adds typed binding schema checks, duplicate detection,
count/byte limits, panic containment, and copy-before-commit behavior.
Production Android JNI buffer marshalling has compile and runtime creation
coverage, but its batch path still lacks a native end-to-end fixture and
1/8/64/256-update crossing and copy-cost measurements.
