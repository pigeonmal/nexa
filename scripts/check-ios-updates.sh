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
if ! rg -q "cannot find type 'NexaUpdateStoreConfigV1' in scope" "$scratch/no-ota.out"; then
  cat "$scratch/no-ota.out"
  echo "OTA-disabled probe failed for an unexpected reason" >&2
  exit 1
fi

macos_sdk="$(xcrun --sdk macosx --show-sdk-path)"
host_arch="$(uname -m)"
xcrun --sdk macosx swiftc -warnings-as-errors -swift-version 6 \
  -strict-concurrency=complete -parse-as-library -emit-executable \
  -sdk "$macos_sdk" -I runtime/ios/bindings \
  -target "${host_arch}-apple-macosx14.0" \
  -module-cache-path "$scratch/codec-module-cache" \
  -D NEXA_ENABLE_OTA_STORE -Xcc -DNEXA_ENABLE_OTA_STORE \
  runtime/ios/updates/NexaUpdateStoreTypes.swift \
  runtime/ios/updates/NexaUpdateResourceFrame.swift \
  runtime/ios/updates/NexaOTAResourceInstaller.swift \
  runtime/ios/updates/tests/NexaUpdateResourceFrameHarness.swift \
  -o "$scratch/nexa-update-resource-frame-harness"
"$scratch/nexa-update-resource-frame-harness"

# Exercise the Swift actor against the real Rust install store and program
# loader. The fixture key is deterministic and is only trusted by this test.
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
if [[ "$target_dir" != /* ]]; then target_dir="$repo_root/$target_dir"; fi
python3 "$repo_root/scripts/cargo-safe.py" build --locked -p nexa-runtime-ffi --features ota-store --release
ffi_library="$target_dir/release/libnexa_runtime_ffi.a"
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
  --vm-abi 4 \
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

echo "Nexa iOS OTA wrapper: typechecks, NXRS codec, signed candidate startup, loader health, restart fallback, safe Live flow, TUF NextLaunch staging, and tamper rejection passed"
