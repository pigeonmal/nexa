#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"
scratch="$(mktemp -d "${TMPDIR:-/tmp}/nexa-ios-updates.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT

simulator_sdk="$(xcrun --sdk iphonesimulator --show-sdk-path)"
simulator_target="arm64-apple-ios16.0-simulator"
ota_sources=(
  runtime/ios/updates/NexaUpdateStoreTypes.swift
  runtime/ios/updates/NexaUpdateResourceFrame.swift
  runtime/ios/updates/NexaOTAResourceInstaller.swift
  runtime/ios/updates/NexaUpdateStoreClient.swift
  runtime/ios/portable/NexaPortableContentCatalogs.swift
)

# The Swift flag includes the OTA API in this wrapper; the Clang flag makes
# the header's feature-gated C declarations visible through the module map.
xcrun --sdk iphonesimulator swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -typecheck -sdk "$simulator_sdk" \
  -I runtime/ios/bindings -target "$simulator_target" \
  -module-cache-path "$scratch/ota-module-cache" \
  -D NEXA_ENABLE_OTA_STORE -Xcc -DNEXA_ENABLE_OTA_STORE \
  "${ota_sources[@]}"

# Compile the same module map without the C feature macro. The probe must not
# see OTA-only types in a host that has not opted into the OTA store.
if xcrun --sdk iphonesimulator swiftc -warnings-as-errors -typecheck \
  -sdk "$simulator_sdk" -I runtime/ios/bindings -target "$simulator_target" \
  -module-cache-path "$scratch/no-ota-module-cache" \
  runtime/ios/updates/tests/NexaUpdateOTADisabledProbe.swift \
  >"$scratch/no-ota.out" 2>&1; then
  cat "$scratch/no-ota.out"
  echo "OTA declarations were visible without NEXA_ENABLE_OTA_STORE" >&2
  exit 1
fi
if ! grep -Fq "cannot find type 'NexaUpdateStoreConfigV1' in scope" "$scratch/no-ota.out"; then
  cat "$scratch/no-ota.out"
  echo "OTA-disabled probe failed for an unexpected reason" >&2
  exit 1
fi

macos_sdk="$(xcrun --sdk macosx --show-sdk-path)"
host_arch="$(uname -m)"
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
if [[ "$target_dir" != /* ]]; then target_dir="$repo_root/$target_dir"; fi
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" build --locked -p nexa-runtime-ffi --features ota-store --release
ffi_library="$target_dir/release/libnexa_runtime_ffi.a"
xcrun --sdk macosx swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -parse-as-library -emit-executable \
  -sdk "$macos_sdk" -I runtime/ios/bindings \
  -target "${host_arch}-apple-macosx14.0" \
  -module-cache-path "$scratch/codec-module-cache" \
  -L "$(dirname "$ffi_library")" -lnexa_runtime_ffi \
  -Xlinker -rpath -Xlinker "$(dirname "$ffi_library")" \
  -D NEXA_ENABLE_OTA_STORE -Xcc -DNEXA_ENABLE_OTA_STORE \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  runtime/ios/portable/NexaPortableContentCatalogs.swift \
  runtime/ios/updates/tests/NexaUpdateResourceFrameHarness.swift \
  -o "$scratch/nexa-update-resource-frame-harness"
"$scratch/nexa-update-resource-frame-harness"

# Exercise the Swift actor against the real Rust install store and program
# loader. The fixture key is deterministic and is only trusted by this test.
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  --manifest-path runtime/ios/portable/fixture/delta-generator/Cargo.toml -- \
  signed-update runtime/ios/portable/fixture/portable-counter.nxb \
  "$scratch/candidate.nxota" next-launch
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  --manifest-path runtime/ios/portable/fixture/delta-generator/Cargo.toml -- \
  signed-update runtime/ios/portable/fixture/portable-counter.nxb \
  "$scratch/live.nxota" live
test_tuf_repo="$scratch/ios-portable-tuf-repository"
test_tampered_tuf_repo="$scratch/ios-portable-tuf-tampered-repository"
tuf_fixtures="$repo_root/crates/nexa-cli/tests/data/tuf-publish"
python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked -p nexa-cli -- ota publish \
  --bundle "$scratch/candidate.nxota" \
  --public-key "$scratch/candidate.pub" \
  --host-id ios.test \
  --platform ios \
  --app-id PortableCounter \
  --channel test \
  --vm-abi 6 \
  --render-contract 1 \
  --minimum-release-sequence 1 \
  --allow-capability nexa.core.time.sleep=1 \
  --tuf-repo "$test_tuf_repo" \
  --trusted-root "$tuf_fixtures/root.json" \
  --targets-key "$tuf_fixtures/role-key.pem" \
  --snapshot-key "$tuf_fixtures/role-key.pem" \
  --timestamp-key "$tuf_fixtures/role-key.pem" \
  --expires-at "2999-01-01T00:00:00Z"
cp -R "$test_tuf_repo" "$test_tampered_tuf_repo"
python3 - "$test_tampered_tuf_repo/targets" <<'PY'
from pathlib import Path
import sys

targets = Path(sys.argv[1])
files = [path for path in targets.iterdir() if path.is_file()]
if len(files) != 1:
    raise SystemExit(f"expected one TUF target file, found {len(files)}")
target = files[0]
data = bytearray(target.read_bytes())
if not data:
    raise SystemExit("published TUF target unexpectedly empty")
data[-1] ^= 0x80
target.write_bytes(data)
PY
portable_sources=(
  runtime/ios/primitives/NexaPortableNativePrimitives.swift
  runtime/ios/bindings/NexaPortableAsync.swift
  runtime/ios/bindings/NexaPortableRuntime.swift
  runtime/ios/portable/NexaPortableRuntimeBootstrap.swift
  runtime/ios/bindings/NexaPortableBindingStore.swift
  runtime/ios/portable/NexaPortableProgramDecoder.swift
  runtime/ios/portable/NexaPortableNode.swift
  runtime/ios/portable/NexaAotStateHandoff.swift
  runtime/ios/portable/NexaPortableContentCatalogs.swift
  runtime/ios/portable/NexaPortableNodeHost.swift
  runtime/ios/portable/NexaPortableRuntimeSession.swift
  runtime/ios/portable/NexaPortableFastList.swift
)
xcrun --sdk iphonesimulator swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -typecheck \
  -sdk "$simulator_sdk" -target "$simulator_target" \
  -I runtime/ios/bindings -module-cache-path "$scratch/ota-host-module-cache" \
  -D NEXA_ENABLE_OTA_STORE -Xcc -DNEXA_ENABLE_OTA_STORE \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaUpdateStoreClient.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  runtime/ios/updates/NexaOTAHostBootstrap.swift \
  runtime/ios/updates/NexaOTAAppRoot.swift \
  "${portable_sources[@]}"
xcrun --sdk macosx swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -parse-as-library -emit-executable \
  -sdk "$macos_sdk" -target "${host_arch}-apple-macosx14.0" \
  -I runtime/ios/bindings -D NEXA_ENABLE_OTA_STORE \
  -Xcc -DNEXA_ENABLE_OTA_STORE -L "$(dirname "$ffi_library")" \
  -lnexa_runtime_ffi -module-cache-path "$scratch/candidate-module-cache" \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaUpdateStoreClient.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  runtime/ios/updates/NexaOTAHostBootstrap.swift \
  "${portable_sources[@]}" \
  runtime/ios/updates/tests/NexaUpdateCandidateHarness.swift \
  -o "$scratch/nexa-update-candidate-harness"
"$scratch/nexa-update-candidate-harness" \
  runtime/ios/portable/fixture/portable-counter.nxb \
  "$scratch/candidate.nxota" "$scratch/live.nxota" \
  "$scratch/candidate.pub" "$scratch/store" \
  "$tuf_fixtures/root.json" "$test_tuf_repo" "$test_tampered_tuf_repo"

# Phase 6 image-format harness: PNG/JPEG/WebP fixtures flow NXRS decode ->
# installer -> artifact-scoped resolver lookup (+ ImageIO decode), and
# content catalogs validate/roll back per artifact. macOS host only.
xcrun --sdk macosx swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -parse-as-library -emit-executable \
  -sdk "$macos_sdk" -target "${host_arch}-apple-macosx14.0" \
  -I runtime/ios/bindings -D NEXA_ENABLE_OTA_STORE \
  -Xcc -DNEXA_ENABLE_OTA_STORE -L "$(dirname "$ffi_library")" \
  -lnexa_runtime_ffi -module-cache-path "$scratch/image-format-module-cache" \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  "${portable_sources[@]}" \
  runtime/ios/updates/tests/NexaOTAImageFormatHarness.swift \
  -o "$scratch/nexa-ota-image-format-harness"
"$scratch/nexa-ota-image-format-harness"

# Phase 7 live-handoff harness: native NXAH v1 encoder golden vector
# (byte-identical to the Rust encoder) plus the deterministic
# Live-deferral arbitration table. macOS host only.
xcrun --sdk macosx swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -parse-as-library -emit-executable \
  -sdk "$macos_sdk" -target "${host_arch}-apple-macosx14.0" \
  -I runtime/ios/bindings -D NEXA_ENABLE_OTA_STORE \
  -Xcc -DNEXA_ENABLE_OTA_STORE -L "$(dirname "$ffi_library")" \
  -lnexa_runtime_ffi -module-cache-path "$scratch/live-handoff-module-cache" \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaUpdateStoreClient.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  runtime/ios/updates/NexaOTAHostBootstrap.swift \
  "${portable_sources[@]}" \
  runtime/ios/updates/tests/NexaLiveHandoffHarness.swift \
  -o "$scratch/nexa-live-handoff-harness"
"$scratch/nexa-live-handoff-harness"

# Phase 7 pony-effect harness: one installed host binary mounts the v1
# baseline, stages the signed Live candidate (new Details screen/component
# tree, greetingFor function, navigation route, strings/theme catalogs and
# pony image), imports NXAH AOT state through the FFI, Live-commits, and
# asserts counter preservation + catalog/resource resolution. Fixtures are
# emitted by the deterministic nexa-updates example (same construction as
# crates/nexa-updates/tests/pony_effect_live_ota.rs).
pony_fixtures="$scratch/pony-fixtures"
pony_ids="$(CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked -p nexa-updates --example emit_pony_effect_fixtures -- "$pony_fixtures")"
pony_image_id="$(printf '%s\n' "$pony_ids" | sed -n 's/^IMAGE_ID=//p')"
pony_strings_id="$(printf '%s\n' "$pony_ids" | sed -n 's/^STRINGS_ID=//p')"
pony_theme_id="$(printf '%s\n' "$pony_ids" | sed -n 's/^THEME_ID=//p')"
[[ -n "$pony_image_id" && -n "$pony_strings_id" && -n "$pony_theme_id" ]] || {
  echo "pony fixture emitter did not report resource ids: $pony_ids" >&2; exit 1; }
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked -p nexa-cli -- ota build \
  --program "$pony_fixtures/pony-candidate.nxb" \
  --resource "$pony_image_id=$pony_fixtures/pony.png" \
  --resource "$pony_strings_id=$pony_fixtures/en.strings.json" \
  --resource "$pony_theme_id=$pony_fixtures/default.theme.json" \
  --signing-key "$pony_fixtures/pony-effect.seed" \
  --key-id pony-effect-key \
  --release-sequence 2 \
  --platform ios \
  --channel test \
  --host-id ios.pony-effect \
  --vm-abi 6 \
  --activation live \
  --out "$scratch/pony-candidate.nxota"
xcrun --sdk macosx swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -parse-as-library -emit-executable \
  -sdk "$macos_sdk" -target "${host_arch}-apple-macosx14.0" \
  -I runtime/ios/bindings -D NEXA_ENABLE_OTA_STORE \
  -Xcc -DNEXA_ENABLE_OTA_STORE -L "$(dirname "$ffi_library")" \
  -lnexa_runtime_ffi -module-cache-path "$scratch/pony-effect-module-cache" \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaUpdateStoreClient.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  runtime/ios/updates/NexaOTAHostBootstrap.swift \
  "${portable_sources[@]}" \
  runtime/ios/updates/tests/NexaOTALiveHandoffHarness.swift \
  -o "$scratch/nexa-ota-live-handoff-harness"
"$scratch/nexa-ota-live-handoff-harness" \
  "$pony_fixtures/pony-baseline.nxb" \
  "$scratch/pony-candidate.nxota" \
  "$pony_fixtures/pony-effect.pub" \
  "$scratch/pony-effect-store"

# Phase 7 closure harness: same pony fixtures/host binary — removed-route
# deferral, seed-before-first-render (counter 42 at first snapshot), and
# applied NXAH navigation path through Track 1's mountLiveCandidate.
xcrun --sdk macosx swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -parse-as-library -emit-executable \
  -sdk "$macos_sdk" -target "${host_arch}-apple-macosx14.0" \
  -I runtime/ios/bindings -D NEXA_ENABLE_OTA_STORE \
  -Xcc -DNEXA_ENABLE_OTA_STORE -L "$(dirname "$ffi_library")" \
  -lnexa_runtime_ffi -module-cache-path "$scratch/phase7-closure-module-cache" \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaUpdateStoreClient.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  runtime/ios/updates/NexaOTAHostBootstrap.swift \
  "${portable_sources[@]}" \
  runtime/ios/updates/tests/NexaOTAPhase7ClosureHarness.swift \
  -o "$scratch/nexa-ota-phase7-closure-harness"
"$scratch/nexa-ota-phase7-closure-harness" \
  "$pony_fixtures/pony-baseline.nxb" \
  "$scratch/pony-candidate.nxota" \
  "$pony_fixtures/pony-effect.pub" \
  "$scratch/phase7-closure-store"

# Phase 6 restart-recovery harness: build a seq-3 candidate (same fixture
# signing seed as the delta-generator bundles) carrying its own image
# resource, then drive unresolved-candidate relaunch recovery.
restart_signing_key="$scratch/ios-restart-recovery.seed"
restart_source="$scratch/ios-restart-recovery.nx"
restart_png="$scratch/assets/images/restart_recovery.png"
python3 - "$restart_signing_key" "$restart_png" "$restart_source" <<'PY'
from pathlib import Path
import struct
import sys
import zlib

Path(sys.argv[1]).write_bytes(bytes([7]) * 32)
source = Path(sys.argv[3])
source.write_text('''app PortableCounter {
    screen Home {
        Image(asset: "restart_recovery.png", description: "Restart recovery test image", fit: Fill)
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
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked -p nexa-cli -- ota build \
  --source "$restart_source" \
  --signing-key "$restart_signing_key" \
  --key-id ios-fixture-key \
  --release-sequence 3 \
  --platform ios \
  --channel test \
  --host-id ios.test \
  --vm-abi 6 \
  --activation next-launch \
  --out "$scratch/candidate3.nxota"
python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked -p nexa-cli -- ota verify \
  --bundle "$scratch/candidate3.nxota" \
  --public-key "$scratch/candidate.pub" \
  --host-id ios.test \
  --platform ios \
  --app-id PortableCounter \
  --channel test \
  --vm-abi 6 \
  --render-contract 1 \
  --minimum-release-sequence 1 \
  --allow-capability nexa.core.time.sleep=1
xcrun --sdk macosx swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -parse-as-library -emit-executable \
  -sdk "$macos_sdk" -target "${host_arch}-apple-macosx14.0" \
  -I runtime/ios/bindings -D NEXA_ENABLE_OTA_STORE \
  -Xcc -DNEXA_ENABLE_OTA_STORE -L "$(dirname "$ffi_library")" \
  -lnexa_runtime_ffi -module-cache-path "$scratch/restart-recovery-module-cache" \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaUpdateStoreClient.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  runtime/ios/updates/NexaOTAHostBootstrap.swift \
  "${portable_sources[@]}" \
  runtime/ios/updates/tests/NexaUpdateRestartRecoveryHarness.swift \
  -o "$scratch/nexa-update-restart-recovery-harness"
"$scratch/nexa-update-restart-recovery-harness" \
  runtime/ios/portable/fixture/portable-counter.nxb \
  "$scratch/candidate.nxota" "$scratch/candidate3.nxota" \
  "$scratch/candidate.pub" "$scratch/restart-recovery-store"

echo "Nexa iOS OTA wrapper: typechecks, NXRS codec, signed candidate startup, loader health, restart fallback, safe Live flow, TUF NextLaunch staging, tamper rejection, PNG/JPEG/WebP image formats, cross-reopen restart recovery, NXAH live handoff, and pony-effect Live OTA activation passed"
