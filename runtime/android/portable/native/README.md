# Android portable FFI integration

`NexaPortableBindings.kt` and `NexaPortableBindingsJni.cpp` are the Android
adapter for `crates/nexa-runtime-ffi/include/nexa_runtime_ffi.h`. The Kotlin
file is intentionally isolated from any other dev client; generated AOT/Dev/OTA
host selection remains unimplemented.

## Wire buffer

Use a direct `ByteBuffer` whose capacity contains exactly the 24-byte records
followed by any referenced variable data. Encoding is little-endian and ignores
the buffer's position. Every record is laid out as:

| Offset | Width | Field |
|---:|---:|---|
| 0 | 8 | node id |
| 8 | 4 | binding id |
| 12 | 1 | value tag from `nexa_runtime_ffi.h` |
| 13 | 3 | zero reserved bytes |
| 16 | 8 | scalar bytes, or absolute `u32 offset` + `u32 length` |

String and byte offsets are relative to the beginning of the direct buffer.
Payload bytes must begin after the record array. The adapter rejects more than
4,096 updates, more than 1 MiB of referenced variable data, truncated or
unaligned record areas, arithmetic overflow, overlapping duplicate binding
identities, invalid tags, nonzero reserved/padding bytes, out-of-bounds slices,
and malformed UTF-8 before calling Rust. The JNI adapter repeats the checks
before it creates ABI-native records with borrowed pointers into the buffer.
The Rust API copies all accepted variable data before it returns.

`loadProgram` requires a direct buffer and uses its position-to-limit slice,
bounded to the `.nxb` v1 64 MiB limit. `applyProgramDelta` uses the same slice
rule and enforces the 32 MiB NXPD limit; Rust checks the active generation and
separate revision before candidate verification and commit. `programRevision`
returns that patch token. Program info and invocation results use fixed
little-endian direct-buffer records; invocation copies string/byte output to a
caller-provided direct buffer and reports required capacity when it is short.
`copyAppIdentity` allocates from the active program's reported UTF-8 length.
The JNI layer rechecks capacities and contains Java/native exceptions.

`applyBatch` switches to `Dispatchers.Main.immediate` before mutating Compose
state. The sink receives immutable typed update records and should apply them
inside a Compose snapshot transaction. Call it from an event or effect, never
from a composable body.

## Host build wiring

The generated host must copy the Kotlin source under `app/src/main/java` and
enable CMake only for portable/OTA builds. Build `nexa-runtime-ffi` as a Rust
static library for each Android ABI, then pass the matching library and shared
header to CMake using `NEXA_RUNTIME_FFI_LIB` and `NEXA_RUNTIME_FFI_INCLUDE`.
Configure the generated Android Gradle module with `externalNativeBuild.cmake`
pointing at this directory's `CMakeLists.txt`; set `ANDROID_ABI` through the
normal Gradle ABI filters. Link the Rust static library with its target's
required system libraries as reported by the Rust Android target. Pure AOT
hosts must omit both this library and the portable source tree.

`scripts/check-android-portable.sh` builds the real `aarch64-linux-android`
archive with installed target std or builds it from installed `rust-src`; an
ABI stub is only used when neither is available. The pinned NDK 28.2.13676358
gate cross-compiles the arm64 Rust FFI library. Its optional
`NEXA_ANDROID_DEVICE_SMOKE=1` path runs on the `Ajami_Android12` emulator and
verifies both malformed-program cleanup and a valid compiler-generated app
load, stateful Button dispatch, and binding refresh through JNI.

On Linux, `bash scripts/check-android-portable-jni-linux.sh` is a host-only
smoke test using a JDK (17 or later), a C++17 compiler and the installed Rust
toolchain. It links both production JNI translation units with the Release
Rust archive and checks binary loading, stateful invocation, unchanged state
after malformed bytecode, and rejection of an invalid OTA store open. It
does not exercise Android ART, Compose rendering, device navigation, or
release performance on a phone.

The JNI adapter wraps `nexa_runtime_create_v1`, so a host can obtain an owned
runtime handle. `NexaPortableAppBootstrap.openProgram` owns the startup sequence:
it registers the host-trusted `Time.sleep` grant before load, passes the bounded
program to Rust verification, opens the decoded session, and destroys any
untransferred handle on failure. `NexaPortableRuntimeSession.open(ownedRuntime)`
remains available to callers that have already loaded a program. The checked-in
counter program is regenerated from its `.nx` source by the compiler example
and checked for byte-for-byte freshness in `scripts/check-android-portable.sh`.
The Android 12 emulator gate links the real Rust FFI library, rejects malformed
bytecode, loads the valid program, decodes its state/render snapshot, dispatches
the state-mutating Button through the VM, and confirms the binding refresh.
Generated host selection, signed-bundle verification/staging, and full UI
interaction parity remain open.
