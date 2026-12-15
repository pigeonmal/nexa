#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fixture="$repo_root/runtime/android/portable/build-fixture"
android_sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [[ -z "$android_sdk" ]]; then
    echo "Set ANDROID_HOME or ANDROID_SDK_ROOT to an Android SDK installation." >&2
    exit 2
fi
ndk_version="28.2.13676358"
ndk="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-$android_sdk/ndk/$ndk_version}}"
if [[ "$(basename "$ndk")" != "$ndk_version" ]]; then
    echo "This gate is pinned to Android NDK $ndk_version; found $ndk." >&2
    exit 2
fi
if [[ -z "$ndk" || ! -d "$ndk/toolchains/llvm" ]]; then
    echo "Could not find an Android NDK under $android_sdk/ndk or ANDROID_NDK_HOME." >&2
    exit 2
fi
case "$(uname -s)" in
    Darwin) host_tag="darwin-x86_64" ;;
    Linux) host_tag="linux-x86_64" ;;
    *) echo "Unsupported NDK host: $(uname -s)" >&2; exit 2 ;;
esac
ndk_bin="$ndk/toolchains/llvm/prebuilt/$host_tag/bin"
if [[ ! -x "$ndk_bin/aarch64-linux-android24-clang" ]]; then
    echo "Missing NDK arm64 compiler in $ndk_bin." >&2
    exit 2
fi
scratch="$(mktemp -d "${TMPDIR:-/tmp}/nexa-android-portable.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT

generated_program="$scratch/portable-counter.nxb"
python3 "$repo_root/scripts/cargo-safe.py" run --locked --quiet -p nexa-compiler --example emit_android_portable_fixture -- "$generated_program"
cmp "$fixture/app/src/androidTest/assets/portable-counter.nxb" "$generated_program"

# ABI 6 aggregate-state fixture: regenerate from the shared .nx source and
# byte-compare against the committed JVM-test resources and device-test
# asset so lowering drift fails here instead of silently changing fixtures.
abi56_program="$scratch/portable-abi56-records.nxb"
abi56_snapshot="$scratch/portable-abi56-records.nxvs"
python3 "$repo_root/scripts/cargo-safe.py" run --locked --quiet -p nexa-compiler --example emit_portable_fixture -- \
    "$repo_root/crates/nexa-compiler/tests/fixtures/portable-abi56-records.nx" \
    "$abi56_program" "$abi56_snapshot" 6
cmp "$fixture/app/src/test/resources/portable-abi56-records.nxb" "$abi56_program"
cmp "$fixture/app/src/test/resources/portable-abi56-records.nxvs" "$abi56_snapshot"
cmp "$fixture/app/src/androidTest/assets/portable-abi56-records.nxb" "$abi56_program"

# These bundles are generated only for fixture instrumentation. The fixed
# seed is public test material and must never be reused for a product release.
test_signing_key="$scratch/android-portable-fixture-test.seed"
test_public_key="$scratch/android-portable-fixture-test.public"
ota_source="$scratch/portable-counter-ota.nx"
image_ota_source="$scratch/abi4-image-candidate.nx"
python3 - "$test_signing_key" "$test_public_key" <<'PY'
from pathlib import Path
import sys

Path(sys.argv[1]).write_bytes(bytes([7]) * 32)
Path(sys.argv[2]).write_bytes(bytes.fromhex(
    "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c"
))
PY
python3 - "$image_ota_source" "$scratch/assets/images/abi4_magenta_120.png" <<'PY'
from pathlib import Path
import struct
import sys
import zlib

source = Path(sys.argv[1])
source.write_text('''app PortableCounter {
    screen Home {
        // This 120x120 PNG uses the intrinsic size carried by ABI 4 Image.
        Image(asset: "abi4_magenta_120.png", description: "ABI 4 magenta test image", fit: Fill)
    }
    NavigationStack(root: Home)
}
''')

def chunk(kind: bytes, data: bytes) -> bytes:
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

width = height = 120
row = b"\x00" + bytes((255, 0, 255)) * width
pixels = row * height
png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(pixels))
    + chunk(b"IEND", b"")
)
asset = Path(sys.argv[2])
asset.parent.mkdir(parents=True, exist_ok=True)
asset.write_bytes(png)
PY
python3 - "$fixture/app/src/androidTest/assets/portable-counter.nx" "$ota_source" <<'PY'
from pathlib import Path
import sys

source = Path(sys.argv[1]).read_text()
needle = 'Text("Portable row")'
replacement = 'Text("OTA candidate row")'
if source.count(needle) != 1:
    raise SystemExit("fixture source no longer has the expected single portable row template")
Path(sys.argv[2]).write_text(source.replace(needle, replacement, 1))
PY

build_test_bundle() {
    ota_activation="$1"
    ota_release_sequence="$2"
    ota_output="$3"
    ota_host_id="${4:-android.portable.fixture}"
    bundle_source="${5:-$ota_source}"
    python3 "$repo_root/scripts/cargo-safe.py" run --locked --quiet -p nexa-cli -- ota build \
        --source "$bundle_source" \
        --signing-key "$test_signing_key" \
        --key-id android-portable-instrumentation-test \
        --release-sequence "$ota_release_sequence" \
        --platform android \
        --channel production \
        --host-id "$ota_host_id" \
        --vm-abi 6 \
        --activation "$ota_activation" \
        --out "$ota_output"
    python3 "$repo_root/scripts/cargo-safe.py" run --locked --quiet -p nexa-cli -- ota verify \
        --bundle "$ota_output" \
        --public-key "$test_public_key" \
        --host-id "$ota_host_id" \
        --platform android \
        --app-id PortableCounter \
        --channel production \
        --vm-abi 6 \
        --render-contract 1 \
        --minimum-release-sequence 1 \
        --allow-capability nexa.core.time.sleep=1
}

test_next_launch_2="$scratch/portable-counter-next-launch-2.nxota"
test_next_launch_3="$scratch/portable-counter-next-launch-3.nxota"
test_live_2="$scratch/portable-counter-live-2.nxota"
test_tuf_repo="$scratch/portable-counter-tuf-repository"
test_generated_host_bundle="$scratch/portable-counter-generated-host-2.nxota"
test_generated_tuf_repo="$scratch/portable-counter-generated-host-tuf-repository"
build_test_bundle next-launch 2 "$test_next_launch_2"
build_test_bundle next-launch 3 "$test_next_launch_3"
build_test_bundle live 2 "$test_live_2"

# TUF signing keys and root are repository fixtures with public test material.
# This local repository is copied into Android test assets; instrumentation
# opens its file:// metadata and targets paths through the production JNI.
tuf_fixtures="$repo_root/crates/nexa-cli/tests/data/tuf-publish"
python3 "$repo_root/scripts/cargo-safe.py" run --locked --quiet -p nexa-cli -- ota publish \
    --bundle "$test_next_launch_2" \
    --public-key "$test_public_key" \
    --tuf-repo "$test_tuf_repo" \
    --trusted-root "$tuf_fixtures/root.json" \
    --targets-key "$tuf_fixtures/role-key.pem" \
    --snapshot-key "$tuf_fixtures/role-key.pem" \
    --timestamp-key "$tuf_fixtures/role-key.pem" \
    --expires-at "2999-01-01T00:00:00Z" \
    --allow-capability nexa.core.time.sleep=1
build_test_bundle next-launch 2 "$test_generated_host_bundle" dev.nexa.runtime.portable.generated "$image_ota_source"
python3 "$repo_root/scripts/cargo-safe.py" run --locked --quiet -p nexa-cli -- ota publish \
    --bundle "$test_generated_host_bundle" \
    --public-key "$test_public_key" \
    --tuf-repo "$test_generated_tuf_repo" \
    --trusted-root "$tuf_fixtures/root.json" \
    --targets-key "$tuf_fixtures/role-key.pem" \
    --snapshot-key "$tuf_fixtures/role-key.pem" \
    --timestamp-key "$tuf_fixtures/role-key.pem" \
    --expires-at "2999-01-01T00:00:00Z" \
    --allow-capability nexa.core.time.sleep=1

rust_target="aarch64-linux-android"
rust_target_libdir="$(rustc --print target-libdir --target "$rust_target" 2>/dev/null || true)"
rust_sysroot="$(rustc --print sysroot 2>/dev/null || true)"
rust_library_sources="$rust_sysroot/lib/rustlib/src/rust/library"
has_target_std=false
if [[ -n "$rust_target_libdir" ]] && compgen -G "$rust_target_libdir/libcore-*.rlib" >/dev/null; then
    has_target_std=true
fi
ffi_lib=""
if [[ "$has_target_std" == true || -f "$rust_library_sources/Cargo.toml" ]]; then
    cargo_target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
    if [[ "$has_target_std" == true ]]; then
        echo "Building real nexa-runtime-ffi for $rust_target with NDK $ndk_version."
        CARGO_TARGET_DIR="$cargo_target_dir" \
            CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$ndk_bin/aarch64-linux-android21-clang" \
            CC_aarch64_linux_android="$ndk_bin/aarch64-linux-android24-clang" \
            AR_aarch64_linux_android="$ndk_bin/llvm-ar" \
            python3 "$repo_root/scripts/cargo-safe.py" build --locked -p nexa-runtime-ffi --target "$rust_target" --release --features ota-store
    else
        echo "Rust target $rust_target stdlib is missing; building it from installed rust-src."
        CARGO_TARGET_DIR="$cargo_target_dir" \
            CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$ndk_bin/aarch64-linux-android21-clang" \
            CC_aarch64_linux_android="$ndk_bin/aarch64-linux-android24-clang" \
            AR_aarch64_linux_android="$ndk_bin/llvm-ar" \
            RUSTC_BOOTSTRAP=1 \
            python3 "$repo_root/scripts/cargo-safe.py" -Z build-std=std,panic_abort build --locked -p nexa-runtime-ffi --target "$rust_target" --release --features ota-store
    fi
    ffi_lib="$cargo_target_dir/$rust_target/release/libnexa_runtime_ffi.a"
    if [[ ! -f "$ffi_lib" ]]; then
        echo "Cargo succeeded but did not produce $ffi_lib." >&2
        exit 1
    fi
else
    echo "Rust target $rust_target stdlib is not installed; linking JNI against the ABI stub."
    # This stub proves symbol compatibility and links the Android JNI adapter;
    # it does not exercise Rust runtime behavior.
    cat > "$scratch/ffi_stub.c" <<'C'
#include "nexa_runtime_ffi.h"
NexaRuntime *nexa_runtime_create_v1(uint64_t generation) { (void) generation; return (NexaRuntime *) 1; }
void nexa_runtime_destroy_v1(NexaRuntime *runtime) { (void) runtime; }
NexaFfiStatus nexa_runtime_load_program_v1(NexaRuntime *runtime, const uint8_t *program, uint32_t length, uint64_t generation) {
    (void) runtime; (void) program; (void) length; (void) generation; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_load_program_at_revision_v1(NexaRuntime *runtime, const uint8_t *program, uint32_t length, uint64_t generation, uint64_t revision) {
    (void) runtime; (void) program; (void) length; (void) generation; (void) revision; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_seed_state_snapshot_v1(NexaRuntime *runtime, const uint8_t *snapshot, uint32_t snapshot_length, uint64_t expected_generation, uint64_t expected_state_revision) {
    (void) runtime; (void) snapshot; (void) snapshot_length; (void) expected_generation; (void) expected_state_revision; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_apply_program_delta_v1(NexaRuntime *runtime, const uint8_t *delta, uint32_t length, uint64_t generation) {
    (void) runtime; (void) delta; (void) length; (void) generation; return NEXA_FFI_STALE_GENERATION;
}
NexaFfiStatus nexa_runtime_program_revision_v1(NexaRuntime *runtime, uint64_t *revision) {
    (void) runtime; (void) revision; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_program_info_v1(NexaRuntime *runtime, NexaRuntimeProgramInfo *info) {
    (void) runtime; (void) info; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_program_snapshot_info_v1(NexaRuntime *runtime, NexaRuntimeSnapshotInfo *info) {
    (void) runtime; (void) info; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_copy_program_snapshot_v1(
    NexaRuntime *runtime, uint64_t generation, uint64_t state_revision,
    uint8_t *program, uint32_t program_capacity, uint32_t *required_program,
    uint8_t *state, uint32_t state_capacity, uint32_t *required_state) {
    (void) runtime; (void) generation; (void) state_revision;
    (void) program; (void) program_capacity; (void) required_program;
    (void) state; (void) state_capacity; (void) required_state;
    return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_fork_program_delta_v1(
    NexaRuntime *active, const uint8_t *delta, uint32_t length,
    uint64_t generation, NexaRuntime **candidate) {
    (void) active; (void) delta; (void) length; (void) generation;
    if (candidate != NULL) *candidate = NULL;
    return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_copy_app_identity_v1(NexaRuntime *runtime, uint8_t *output, uint32_t capacity, uint32_t *required) {
    (void) runtime; (void) output; (void) capacity; (void) required; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_invoke_v1(NexaRuntime *runtime, uint32_t function_id, NexaVmResult *value, uint8_t *output, uint32_t capacity, uint32_t *required) {
    (void) runtime; (void) function_id; (void) value; (void) output; (void) capacity; (void) required; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_copy_state_snapshot_v1(NexaRuntime *runtime, uint64_t generation, uint64_t revision, uint8_t *output, uint32_t length) { return NEXA_FFI_INVALID_PROGRAM; }
NexaFfiStatus nexa_runtime_enable_navigation_v1(NexaRuntime *runtime) {
    return NEXA_FFI_INVALID_PROGRAM;
}
uint32_t nexa_runtime_navigation_return_id_v1(NexaRuntime *runtime, uint32_t capability_id) {
    return 0;
}
NexaFfiStatus nexa_runtime_define_capability_typed_v1(
    NexaRuntime *runtime,
    uint32_t capability_id,
    const uint8_t *stable_id,
    uint32_t stable_len,
    uint32_t abi_version,
    const uint8_t *argument_types,
    uint32_t argument_len,
    const uint8_t *result_type,
    uint32_t result_len,
    uint8_t effect_flags) {
    return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_resume_async_generic_v1(
    NexaRuntime *runtime,
    const NexaEffectTokenV1 *effect,
    uint8_t completion_kind,
    uint8_t value_tag,
    const uint8_t *value_bytes,
    uint32_t value_len,
    uint8_t failure_tag,
    const uint8_t *failure_bytes,
    uint32_t failure_len,
    uint8_t *out_completed) {
    return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_poll_navigation_event_v1(
    NexaRuntime *runtime,
    uint8_t *output,
    uint32_t output_capacity,
    uint32_t *required_length) {
    return NEXA_FFI_QUEUE_EMPTY;
}
NexaFfiStatus nexa_runtime_define_capability_v1(NexaRuntime *runtime, const NexaCapabilityGrantV1 *grant) {
    (void) runtime; (void) grant; return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_start_async_v1(
    NexaRuntime *runtime, uint32_t function_id, const NexaValueV1 *arguments,
    uint32_t argument_count, const NexaTaskOwnerV1 *owner,
    NexaTaskTokenV1 *out_task, uint8_t *out_completed) {
    (void) runtime; (void) function_id; (void) arguments; (void) argument_count; (void) owner;
    if (out_task != NULL) { out_task->runtime_instance = 0; out_task->generation = 0; out_task->task_id = 0; }
    if (out_completed != NULL) *out_completed = 0;
    return NEXA_FFI_INVALID_PROGRAM;
}
NexaFfiStatus nexa_runtime_poll_effect_v1(
    NexaRuntime *runtime, uint8_t *output, uint32_t capacity, uint32_t *required_length) {
    (void) runtime; (void) output; (void) capacity;
    if (required_length != NULL) *required_length = 0;
    return NEXA_FFI_QUEUE_EMPTY;
}
NexaFfiStatus nexa_runtime_resume_async_v1(
    NexaRuntime *runtime, const NexaEffectTokenV1 *effect,
    const NexaValueV1 *result, uint32_t error_code, uint8_t *out_completed) {
    (void) runtime; (void) effect; (void) result; (void) error_code;
    if (out_completed != NULL) *out_completed = 0;
    return NEXA_FFI_INVALID_TOKEN;
}
NexaFfiStatus nexa_runtime_cancel_task_v1(NexaRuntime *runtime, const NexaTaskTokenV1 *task) {
    (void) runtime; (void) task; return NEXA_FFI_INVALID_TOKEN;
}
NexaFfiStatus nexa_runtime_define_binding_v1(NexaRuntime *runtime, uint64_t node, uint32_t binding, uint8_t tag, uint8_t nullable) {
    (void) runtime; (void) node; (void) binding; (void) tag; (void) nullable; return NEXA_FFI_OK;
}
NexaFfiStatus nexa_runtime_apply_binding_updates_v1(NexaRuntime *runtime, const NexaBindingUpdate *updates, uint32_t count, uint64_t generation) {
    (void) runtime; (void) updates; (void) count; (void) generation; return NEXA_FFI_OK;
}
NexaUpdateStatusV1 nexa_update_store_open_v1(const NexaUpdateStoreConfigV1 *config, NexaUpdateStore **out_store) {
    (void) config; if (out_store != NULL) *out_store = NULL; return NEXA_UPDATE_INVALID_VALUE;
}
void nexa_update_store_destroy_v1(NexaUpdateStore *store) { (void) store; }
NexaUpdateStatusV1 nexa_update_store_stage_bundle_v1(NexaUpdateStore *store, const uint8_t *bundle, uint32_t length, uint64_t *sequence) {
    (void) store; (void) bundle; (void) length; if (sequence != NULL) *sequence = 0; return NEXA_UPDATE_INVALID_VALUE;
}
NexaUpdateStatusV1 nexa_update_store_select_startup_v1(NexaUpdateStore *store, NexaUpdateSelectionV1 *selection) {
    (void) store; (void) selection; return NEXA_UPDATE_INVALID_VALUE;
}
NexaUpdateStatusV1 nexa_update_store_copy_selected_v1(NexaUpdateStore *store, uint64_t token, uint8_t *program, uint64_t program_capacity, uint64_t *required_program, uint8_t *resources, uint64_t resource_capacity, uint64_t *required_resources) {
    (void) store; (void) token; (void) program; (void) program_capacity; if (required_program != NULL) *required_program = 0; (void) resources; (void) resource_capacity; if (required_resources != NULL) *required_resources = 0; return NEXA_UPDATE_INVALID_VALUE;
}
NexaUpdateStatusV1 nexa_update_store_copy_candidate_v1(NexaUpdateStore *store, uint8_t *program, uint64_t program_capacity, uint64_t *required_program, uint8_t *resources, uint64_t resource_capacity, uint64_t *required_resources) {
    (void) store; (void) program; (void) program_capacity; if (required_program != NULL) *required_program = 0; (void) resources; (void) resource_capacity; if (required_resources != NULL) *required_resources = 0; return NEXA_UPDATE_INVALID_VALUE;
}
NexaUpdateStatusV1 nexa_update_store_confirm_healthy_v1(NexaUpdateStore *store, uint64_t token) { (void) store; (void) token; return NEXA_UPDATE_INVALID_VALUE; }
NexaUpdateStatusV1 nexa_update_store_report_active_failure_v1(NexaUpdateStore *store) { (void) store; return NEXA_UPDATE_INVALID_VALUE; }
NexaUpdateStatusV1 nexa_update_store_rollback_v1(NexaUpdateStore *store) { (void) store; return NEXA_UPDATE_INVALID_VALUE; }
NexaUpdateStatusV1 nexa_update_store_prepare_live_v1(NexaUpdateStore *store, uint8_t reason, uint64_t *ticket) {
    (void) store; (void) reason; if (ticket != NULL) *ticket = 0; return NEXA_UPDATE_INVALID_VALUE;
}
NexaUpdateStatusV1 nexa_update_store_commit_live_v1(NexaUpdateStore *store, uint64_t ticket, uint64_t *health) {
    (void) store; (void) ticket; if (health != NULL) *health = 0; return NEXA_UPDATE_INVALID_VALUE;
}
NexaUpdateStatusV1 nexa_update_store_import_aot_handoff_v1(NexaUpdateStore *store, const uint8_t *handoff, uint32_t handoff_length, uint64_t source_release_sequence, uint64_t source_generation, uint64_t snapshot_revision, const uint8_t *source_schema_digest, uint64_t *out_prepared_token) {
    (void) store; (void) handoff; (void) handoff_length; (void) source_release_sequence; (void) source_generation; (void) snapshot_revision; (void) source_schema_digest; if (out_prepared_token != NULL) *out_prepared_token = 0; return NEXA_UPDATE_INVALID_VALUE;
}
NexaUpdateStatusV1 nexa_update_store_copy_aot_handoff_snapshot_v1(NexaUpdateStore *store, uint64_t prepared_token, uint8_t *output, uint64_t output_capacity, uint64_t *required_length) {
    (void) store; (void) prepared_token; (void) output; (void) output_capacity; if (required_length != NULL) *required_length = 0; return NEXA_UPDATE_INVALID_VALUE;
}
C
    "$ndk_bin/aarch64-linux-android24-clang" -DNEXA_ENABLE_OTA_STORE=1 -I "$repo_root/crates/nexa-runtime-ffi/include" -c "$scratch/ffi_stub.c" -o "$scratch/ffi_stub.o"
    "$ndk_bin/llvm-ar" rcs "$scratch/libnexa_runtime_ffi.a" "$scratch/ffi_stub.o"
    ffi_lib="$scratch/libnexa_runtime_ffi.a"
fi

project="$scratch/project"
cp -R "$fixture" "$project"
cp "$test_next_launch_2" "$project/app/src/androidTest/assets/portable-counter-next-launch-2.nxota"
cp "$test_next_launch_3" "$project/app/src/androidTest/assets/portable-counter-next-launch-3.nxota"
cp "$test_live_2" "$project/app/src/androidTest/assets/portable-counter-live-2.nxota"
cp "$test_public_key" "$project/app/src/androidTest/assets/portable-counter-ota-test-public-key.bin"
cp "$tuf_fixtures/root.json" "$project/app/src/androidTest/assets/portable-counter-tuf-root.json"
cp -R "$test_tuf_repo" "$project/app/src/androidTest/assets/portable-counter-tuf-repository"
mkdir -p "$project/app/src/main/java/dev/nexa/runtime/portable"
cp "$repo_root"/runtime/android/portable/*.kt \
    "$project/app/src/main/java/dev/nexa/runtime/portable/"
cd "$project"
gradle_tasks=(assembleDebug testDebugUnitTest assembleDebugAndroidTest)
if [[ "${NEXA_ANDROID_DEVICE_SMOKE:-0}" == "1" ]]; then
    gradle_tasks+=(connectedDebugAndroidTest)
fi
./gradlew --no-daemon --stacktrace \
    -PnexaFfiInclude="$repo_root/crates/nexa-runtime-ffi/include" \
    -PnexaFfiLib="$ffi_lib" \
    -PnexaPortableCmake="$repo_root/runtime/android/portable/native/CMakeLists.txt" \
    "${gradle_tasks[@]}"

# Generate a real OTA-mode Android host from project input, then run a second
# instrumentation APK against its generated MainActivity/NexaOTAAppRoot. The
# app-private file URLs below are fixed by the test application id; the test
# copies the local TUF repository there before launch.
generated_input="$scratch/generated-ota-input"
generated_project="$scratch/generated-ota-project"
mkdir -p "$generated_input/config/ota"
cd "$repo_root"
cat > "$generated_input/App.nx" <<'NX'
app PortableCounter { Text("OTA generated baseline") }
NX
cp "$tuf_fixtures/root.json" "$generated_input/config/ota/root.json"
python3 - "$generated_input/nexa.config.nx" "$test_public_key" <<'PY'
from pathlib import Path
import sys

public_key = Path(sys.argv[2]).read_bytes().hex()
Path(sys.argv[1]).write_text(f'''config {{
    android {{ minSdk: 24, targetSdk: 36, applicationId: "dev.nexa.runtime.portable.generated", arch: ["arm64"] }}
    ota {{
        channel: "production",
        trustedKeys {{ "android-portable-instrumentation-test" {{ publicKey: "{public_key}", validFromSequence: 1 }} }},
        repository {{ trustedRoot: "config/ota/root.json", metadataUrl: "file:///data/user/0/dev.nexa.runtime.portable.generated/files/fixture-tuf-repository/metadata/", targetsUrl: "file:///data/user/0/dev.nexa.runtime.portable.generated/files/fixture-tuf-repository/targets/", targetName: "portable-counter-generated-host-2.nxota" }}
    }}
}}
''')
PY
python3 "$repo_root/scripts/cargo-safe.py" run --locked --quiet -p nexa-cli --example generate_ota_android_fixture -- \
    "$generated_input/App.nx" "$generated_project" PortableCounter
generated_android="$generated_project/android"
generated_app="$generated_android/app"
generated_cpp="$generated_app/src/main/cpp"
mkdir -p "$generated_cpp/nexa-runtime/arm64-v8a" \
    "$generated_app/src/androidTest/assets" \
    "$generated_app/src/androidTest/java/dev/nexa/runtime/portable"
cp "$ffi_lib" "$generated_cpp/nexa-runtime/arm64-v8a/libnexa_runtime_ffi.a"
cp -R "$test_generated_tuf_repo" "$generated_app/src/androidTest/assets/portable-counter-tuf-repository"
cp "$test_public_key" "$generated_app/src/androidTest/assets/portable-counter-ota-test-public-key.bin"
cp "$repo_root/runtime/android/portable/generated-host-test/NexaGeneratedOTAHostTest.kt" \
    "$generated_app/src/androidTest/java/dev/nexa/runtime/portable/"
python3 - "$generated_app/build.gradle.kts" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
source = path.read_text()
source = source.replace(
    "defaultConfig {",
    'defaultConfig { testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner";',
    1,
)
source = source.replace(
    "dependencies {",
    '''dependencies {
    androidTestImplementation("androidx.test:core:1.7.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")''',
    1,
)
path.write_text(source)
PY
cd "$generated_android"
./gradlew --no-daemon --stacktrace \
    -PnexaFfiInclude="$repo_root/crates/nexa-runtime-ffi/include" \
    -PnexaFfiLib="$ffi_lib" \
    -PnexaPortableCmake="$repo_root/runtime/android/portable/native/CMakeLists.txt" \
    assembleDebug assembleDebugAndroidTest connectedDebugAndroidTest
if [[ "${NEXA_ANDROID_INSTALL_FIXTURE:-0}" == "1" ]]; then
    ./gradlew --no-daemon --stacktrace \
        -PnexaFfiInclude="$repo_root/crates/nexa-runtime-ffi/include" \
        -PnexaFfiLib="$ffi_lib" \
        -PnexaPortableCmake="$repo_root/runtime/android/portable/native/CMakeLists.txt" \
        installDebug
fi
