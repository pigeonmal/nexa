#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

rust_target="aarch64-apple-ios-sim"
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
if [[ "$target_dir" != /* ]]; then
  target_dir="$repo_root/$target_dir"
fi
app_bundle="$target_dir/ios-portable-fixture/NexaPortableFixture.app"
ffi_library="$target_dir/$rust_target/release/libnexa_runtime_ffi.a"
sdk="$(xcrun --sdk iphonesimulator --show-sdk-path)"
swift_target="arm64-apple-ios17.0-simulator"

if ! rust_target_libdir="$(rustc --print target-libdir --target "$rust_target" 2>/dev/null)" \
  || [[ ! -d "$rust_target_libdir" ]] \
  || ! compgen -G "$rust_target_libdir/libcore-*.rlib" >/dev/null; then
  printf 'Rust target %s is not installed for the active toolchain. Install it explicitly with `rustup target add %s`, then rerun this script.\n' \
    "$rust_target" "$rust_target" >&2
  exit 1
fi

python3 "$repo_root/scripts/cargo-safe.py" build --locked -p nexa-runtime-ffi --target "$rust_target" --release
if [[ ! -f "$ffi_library" ]]; then
  printf 'Rust FFI archive was not produced at %s.\n' "$ffi_library" >&2
  exit 1
fi
mkdir -p "$target_dir/ios-portable-fixture"
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  --manifest-path runtime/ios/portable/fixture/delta-generator/Cargo.toml -- \
  runtime/ios/portable/fixture/portable-counter.nxb 40 \
  "$target_dir/ios-portable-fixture/portable-counter-confirm.nxpd"
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  --manifest-path runtime/ios/portable/fixture/delta-generator/Cargo.toml -- \
  runtime/ios/portable/fixture/portable-counter.nxb 60 \
  "$target_dir/ios-portable-fixture/portable-counter-rollback.nxpd"
rm -rf "$app_bundle"
mkdir -p "$app_bundle"
cp runtime/ios/portable/fixture/Info.plist "$app_bundle/Info.plist"
cp runtime/ios/portable/fixture/portable-counter.nxb "$app_bundle/portable-counter.nxb"
cp "$target_dir/ios-portable-fixture/portable-counter-confirm.nxpd" \
  "$app_bundle/portable-counter-confirm.nxpd"
cp "$target_dir/ios-portable-fixture/portable-counter-rollback.nxpd" \
  "$app_bundle/portable-counter-rollback.nxpd"

sources=(
  runtime/ios/primitives/NexaPortableNativePrimitives.swift
  runtime/ios/bindings/NexaPortableAsync.swift
  runtime/ios/bindings/NexaPortableRuntime.swift
  runtime/ios/bindings/NexaPortableBindingStore.swift
  runtime/ios/portable/NexaPortableRuntimeBootstrap.swift
  runtime/ios/portable/NexaPortableDevBaselineSlot.swift
  runtime/ios/portable/NexaPortableDevProgramFrame.swift
  runtime/ios/portable/NexaPortableDevProgramReceiver.swift
  runtime/ios/portable/NexaPortableDevConnection.swift
  runtime/ios/portable/NexaPortableDevRuntimeRoot.swift
  runtime/ios/portable/NexaPortableProgramDecoder.swift
  runtime/ios/portable/NexaPortableNode.swift
  runtime/ios/portable/NexaPortableContentCatalogs.swift
  runtime/ios/portable/NexaPortableNodeHost.swift
  runtime/ios/portable/NexaPortableRuntimeSession.swift
  runtime/ios/portable/NexaPortableFastList.swift
  runtime/ios/portable/fixture/NexaPortableDevConnectionFixture.swift
  runtime/ios/portable/fixture/PortableFixtureApp.swift
)

xcrun --sdk iphonesimulator swiftc -warnings-as-errors -emit-executable \
  -sdk "$sdk" -target "$swift_target" -I runtime/ios/bindings \
  -L "$(dirname "$ffi_library")" -lnexa_runtime_ffi \
  "${sources[@]}" -o "$app_bundle/NexaPortableFixture"

codesign --force --sign - --timestamp=none "$app_bundle"
printf 'Built iOS portable fixture: %s\n' "$app_bundle"
