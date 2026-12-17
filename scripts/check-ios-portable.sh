#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"
sdk="$(xcrun --sdk iphonesimulator --show-sdk-path)"
target="arm64-apple-ios17.0-simulator"
sources=(
  runtime/ios/primitives/NexaPortableNativePrimitives.swift
  runtime/ios/bindings/NexaPortableAsync.swift
  runtime/ios/bindings/NexaPortableRuntime.swift
  runtime/ios/portable/NexaPortableRuntimeBootstrap.swift
  runtime/ios/portable/NexaPortableDevBaselineSlot.swift
  runtime/ios/portable/NexaPortableDevProgramFrame.swift
  runtime/ios/portable/NexaPortableDevProgramReceiver.swift
  runtime/ios/portable/NexaPortableDevConnection.swift
  runtime/ios/portable/NexaPortableDevRuntimeRoot.swift
  runtime/ios/bindings/NexaPortableBindingStore.swift
  runtime/ios/portable/NexaPortableProgramDecoder.swift
  runtime/ios/portable/NexaPortableNode.swift
  runtime/ios/portable/NexaPortableContentCatalogs.swift
  runtime/ios/portable/NexaPortableNodeHost.swift
  runtime/ios/portable/NexaPortableRuntimeSession.swift
  runtime/ios/portable/NexaPortableFastList.swift
  runtime/ios/portable/NexaAotStateHandoff.swift
  runtime/ios/portable/fixture/NexaPortableDevConnectionFixture.swift
)

xcrun --sdk iphonesimulator swiftc -warnings-as-errors -typecheck \
  -sdk "$sdk" -I runtime/ios/bindings -target "$target" "${sources[@]}"

xcrun --sdk iphonesimulator swiftc -warnings-as-errors -typecheck \
  -sdk "$sdk" -I runtime/ios/bindings -target "$target" \
  "${sources[@]}" runtime/ios/bindings/tests/NexaPortableAsyncTypecheckFixture.swift

module_dir="$(mktemp -d)"
trap 'rm -rf "$module_dir"' EXIT
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo_root/target}" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  --manifest-path runtime/ios/portable/fixture/delta-generator/Cargo.toml -- \
  runtime/ios/portable/fixture/portable-counter.nxb 40 "$module_dir/confirmed.nxpd"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo_root/target}" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  --manifest-path runtime/ios/portable/fixture/delta-generator/Cargo.toml -- \
  runtime/ios/portable/fixture/portable-counter.nxb 60 "$module_dir/rollback.nxpd"
python3 - "$module_dir/confirmed.nxpd" "$module_dir/rollback.nxpd" <<'PY'
from pathlib import Path
import sys

for path_text, base_revision in zip(sys.argv[1:], (40, 60), strict=True):
    frame = Path(path_text).read_bytes()
    if frame[:4] != b"NXPD" or int.from_bytes(frame[4:6], "little") != 1:
        raise SystemExit(f"invalid ProgramDeltaV1 fixture frame: {path_text}")
    if int.from_bytes(frame[12:20], "little") != base_revision:
        raise SystemExit(f"wrong ProgramDeltaV1 base revision: {path_text}")
    if int.from_bytes(frame[20:28], "little") != base_revision + 1:
        raise SystemExit(f"wrong ProgramDeltaV1 next revision: {path_text}")
print("Nexa iOS ProgramDeltaV1 fixtures: NXPD base/next revisions validated")
PY
swiftc -warnings-as-errors -parse-as-library \
  runtime/ios/portable/NexaPortableDevProgramFrame.swift \
  runtime/ios/portable/NexaPortableDevBaselineSlot.swift \
  runtime/ios/bindings/tests/NexaPortableDevProgramFrameHarness.swift \
  -o "$module_dir/dev-program-frame-harness"
"$module_dir/dev-program-frame-harness"
swiftc -warnings-as-errors -parse-as-library \
  runtime/ios/portable/NexaAotStateHandoff.swift \
  runtime/ios/bindings/tests/NexaAotStateHandoffHarness.swift \
  -o "$module_dir/aot-state-handoff-harness"
"$module_dir/aot-state-handoff-harness"

xcrun --sdk iphonesimulator swiftc -warnings-as-errors -emit-module \
  -sdk "$sdk" -I runtime/ios/bindings -target "$target" \
  -module-name NexaPortableRuntime -emit-module-path "$module_dir/NexaPortableRuntime.swiftmodule" \
  "${sources[@]}"

# End-to-end ABI 6 fixture: .nx -> Rust compile_portable -> .nxb -> real
# Rust FFI load on the macOS host -> native decode/mount -> dispatch.
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
if [[ "$target_dir" != /* ]]; then target_dir="$repo_root/$target_dir"; fi
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" build --locked -p nexa-runtime-ffi
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  -p nexa-compiler --example emit_portable_fixture -- \
  crates/nexa-compiler/tests/fixtures/portable-abi56-records.nx \
  "$module_dir/portable-abi56-records.nxb" - 6
macos_sdk="$(xcrun --sdk macosx --show-sdk-path)"
host_arch="$(uname -m)"
build_portable_fixture() {
  xcrun --sdk macosx swiftc -warnings-as-errors -emit-executable \
    -sdk "$macos_sdk" -I runtime/ios/bindings -target "${host_arch}-apple-macosx14.0" \
    -L "$target_dir/debug" -lnexa_runtime_ffi \
    -Xlinker -rpath -Xlinker "$target_dir/debug" \
    runtime/ios/primitives/NexaPortableNativePrimitives.swift \
    runtime/ios/bindings/NexaPortableAsync.swift \
    runtime/ios/bindings/NexaPortableRuntime.swift \
    runtime/ios/bindings/NexaPortableBindingStore.swift \
    runtime/ios/portable/NexaPortableRuntimeBootstrap.swift \
    runtime/ios/portable/NexaPortableProgramDecoder.swift \
    runtime/ios/portable/NexaPortableNode.swift \
    runtime/ios/portable/NexaPortableContentCatalogs.swift \
    runtime/ios/portable/NexaPortableNodeHost.swift \
    runtime/ios/portable/NexaPortableRuntimeSession.swift \
    runtime/ios/portable/NexaPortableFastList.swift \
    "$1" -o "$module_dir/$2"
}
build_portable_fixture runtime/ios/bindings/tests/NexaPortableAbi56FixtureHarness.swift portable-abi56-fixture-harness
"$module_dir/portable-abi56-fixture-harness" "$module_dir/portable-abi56-records.nxb"

CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  -p nexa-compiler --example emit_portable_fixture -- \
  runtime/ios/portable/harness/NexaPortableRowDispatchFixture.nx \
  "$module_dir/portable-row.nxb" - 9
build_portable_fixture runtime/ios/portable/harness/NexaPortableRowDispatchHarness.swift portable-row-harness
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked -p nexa-compiler --example emit_portable_fixture -- \
  runtime/ios/portable/harness/NexaPortableReturnFixture.nx "$module_dir/return.nxb" - 10
"$module_dir/portable-row-harness" "$module_dir/portable-row.nxb" "$module_dir/return.nxb"

CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo_root/target}" python3 "$repo_root/scripts/cargo-safe.py" build --locked -p nexa-runtime-ffi
host_sdk="$(xcrun --sdk macosx --show-sdk-path)"
host_arch="$(uname -m)"
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
if [[ "$target_dir" != /* ]]; then
  target_dir="$repo_root/$target_dir"
fi
xcrun --sdk macosx swiftc -warnings-as-errors -parse-as-library \
  -sdk "$host_sdk" -I runtime/ios/bindings -target "${host_arch}-apple-macosx14.0" \
  -L "$target_dir/debug" -lnexa_runtime_ffi \
  -Xlinker -rpath -Xlinker "$target_dir/debug" \
  runtime/ios/bindings/NexaPortableAsync.swift \
  runtime/ios/bindings/NexaPortableRuntime.swift \
  runtime/ios/bindings/NexaPortableBindingStore.swift \
  runtime/ios/portable/NexaPortableProgramDecoder.swift \
  runtime/ios/portable/NexaPortableNode.swift \
  runtime/ios/portable/NexaPortableContentCatalogs.swift \
  runtime/ios/bindings/tests/NexaPortableProgramDecoderHarness.swift \
  -o "$module_dir/portable-decoder-harness"
# The Kotlin decoder gate generates these same ABI-13 bytes from this source.
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  -p nexa-compiler --example emit_portable_fixture -- \
  crates/nexa-compiler/tests/fixtures/portable-navigation-label-abi13.nx \
  "$module_dir/navigation-label.nxb" - 13
export NEXA_NAVIGATION_LABEL_FIXTURE="$module_dir/navigation-label.nxb"
decoder_fixture_args=()
if [[ -f crates/nexa-compiler/tests/fixtures/portable-extraction-abi6.nxb ]]; then
  decoder_fixture_args+=(crates/nexa-compiler/tests/fixtures/portable-extraction-abi6.nxb)
fi
# bash 3.2 treats an empty "${array[@]}" expansion as unbound under set -u.
if [[ ${#decoder_fixture_args[@]} -gt 0 ]]; then
  "$module_dir/portable-decoder-harness" "${decoder_fixture_args[@]}"
else
  "$module_dir/portable-decoder-harness"
fi

unset NEXA_NAVIGATION_LABEL_FIXTURE

# Per-identity publication: unchanged entries keep their exact observed box,
# changed entries update only their own box, and structure changes are the
# only store-level publications.
xcrun --sdk macosx swiftc -warnings-as-errors -parse-as-library \
  -sdk "$host_sdk" -I runtime/ios/bindings -target "${host_arch}-apple-macosx14.0" \
  -L "$target_dir/debug" -lnexa_runtime_ffi \
  -Xlinker -rpath -Xlinker "$target_dir/debug" \
  runtime/ios/bindings/NexaPortableAsync.swift \
  runtime/ios/bindings/NexaPortableRuntime.swift \
  runtime/ios/bindings/NexaPortableBindingStore.swift \
  runtime/ios/portable/NexaPortableProgramDecoder.swift \
  runtime/ios/portable/NexaPortableNode.swift \
  runtime/ios/portable/NexaPortableContentCatalogs.swift \
  runtime/ios/bindings/tests/NexaPortableBindingStoreHarness.swift \
  -o "$module_dir/portable-binding-store-harness"
"$module_dir/portable-binding-store-harness"

# Receiver transaction harness: NXPF mount then verified NXPD preserves
# per-identity values and stable node identities; a rejected patch and a
# failed native mount both retain the last known good session.
xcrun --sdk macosx swiftc -warnings-as-errors -parse-as-library \
  -sdk "$host_sdk" -I runtime/ios/bindings -target "${host_arch}-apple-macosx14.0" \
  -L "$target_dir/debug" -lnexa_runtime_ffi \
  -Xlinker -rpath -Xlinker "$target_dir/debug" \
  runtime/ios/primitives/NexaPortableNativePrimitives.swift \
  runtime/ios/bindings/NexaPortableAsync.swift \
  runtime/ios/bindings/NexaPortableRuntime.swift \
  runtime/ios/bindings/NexaPortableBindingStore.swift \
  runtime/ios/portable/NexaPortableRuntimeBootstrap.swift \
  runtime/ios/portable/NexaPortableDevBaselineSlot.swift \
  runtime/ios/portable/NexaPortableDevProgramFrame.swift \
  runtime/ios/portable/NexaPortableDevProgramReceiver.swift \
  runtime/ios/portable/NexaPortableProgramDecoder.swift \
  runtime/ios/portable/NexaPortableNode.swift \
  runtime/ios/portable/NexaPortableContentCatalogs.swift \
  runtime/ios/portable/NexaPortableNodeHost.swift \
  runtime/ios/portable/NexaPortableRuntimeSession.swift \
  runtime/ios/portable/NexaPortableFastList.swift \
  runtime/ios/bindings/tests/NexaPortableDevReceiverHarness.swift \
  -o "$module_dir/portable-dev-receiver-harness"
"$module_dir/portable-dev-receiver-harness" \
  runtime/ios/portable/fixture/portable-counter.nxb \
  "$module_dir/confirmed.nxpd" "$module_dir/rollback.nxpd"

bash scripts/check-ios-portable-transport.sh
