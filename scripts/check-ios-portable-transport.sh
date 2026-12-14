#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
if [[ "$target_dir" != /* ]]; then
  target_dir="$repo_root/$target_dir"
fi
scratch="$(mktemp -d "${TMPDIR:-/tmp}/nexa-ios-portable-transport.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT

python3 "$repo_root/scripts/cargo-safe.py" build --locked -p nexa-runtime-ffi
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  --manifest-path runtime/ios/portable/fixture/delta-generator/Cargo.toml -- \
  runtime/ios/portable/fixture/portable-counter.nxb 40 "$scratch/confirmed.nxpd"
CARGO_TARGET_DIR="$target_dir" python3 "$repo_root/scripts/cargo-safe.py" run --quiet --locked \
  --manifest-path runtime/ios/portable/fixture/delta-generator/Cargo.toml -- \
  runtime/ios/portable/fixture/portable-counter.nxb 60 "$scratch/rollback.nxpd"

cat > "$scratch/TransportMain.swift" <<'SWIFT'
import Darwin
import Foundation

@main
struct NexaPortableDevTransportMain {
    @MainActor
    static func main() async {
        guard CommandLine.arguments.count == 4,
              let baseline = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])),
              let confirmed = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[2])),
              let rollback = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[3])) else {
            fputs("portable transport harness requires baseline and two NXPD fixtures\n", stderr)
            exit(EXIT_FAILURE)
        }
        let result = await NexaPortableDevConnectionFixture.run(
            baselineProgram: baseline,
            confirmedDelta: confirmed,
            rollbackDelta: rollback
        )
        print(result)
        if !result.hasPrefix("PASS ·") { exit(EXIT_FAILURE) }
    }
}
SWIFT

sdk="$(xcrun --sdk macosx --show-sdk-path)"
host_arch="$(uname -m)"
swift_sources=(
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
  "$scratch/TransportMain.swift"
)
xcrun --sdk macosx swiftc -warnings-as-errors -emit-executable \
  -sdk "$sdk" -I runtime/ios/bindings -target "${host_arch}-apple-macosx14.0" \
  -L "$target_dir/debug" -lnexa_runtime_ffi \
  -Xlinker -rpath -Xlinker "$target_dir/debug" \
  "${swift_sources[@]}" -o "$scratch/portable-transport-harness"
"$scratch/portable-transport-harness" \
  runtime/ios/portable/fixture/portable-counter.nxb \
  "$scratch/confirmed.nxpd" "$scratch/rollback.nxpd"
