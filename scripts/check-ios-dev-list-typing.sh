#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

sdk="$(xcrun --sdk iphonesimulator --show-sdk-path)"
target="arm64-apple-ios17.0-simulator"
prototype="phase0/ios/NexaDevTypedRowPrototype.swift"

scripts/check-ios-dev-fastlist-typed-subset.sh

xcrun --sdk iphonesimulator swiftc -warnings-as-errors -typecheck \
  -sdk "$sdk" -target "$target" "$prototype"

python3 - "$prototype" runtime/ios/NexaDevRenderer.swift <<'PY'
from pathlib import Path
import sys

prototype_path = Path(sys.argv[1])
renderer_path = Path(sys.argv[2])
prototype = prototype_path.read_text()
renderer = renderer_path.read_text()
if "AnyView" in prototype:
    raise SystemExit(f"typed-row prototype regressed: {prototype_path} contains AnyView")

def line_for(offset: int) -> int:
    return renderer.count("\n", 0, offset) + 1

def region(start: str, end: str) -> tuple[str, int, int]:
    begin = renderer.index(start)
    finish = renderer.index(end, begin)
    return renderer[begin:finish], begin, finish

list_host, _, _ = region(
    "struct NexaDevFastList<", "@MainActor\nstruct NexaDevNodeList"
)
if "AnyView" in list_host:
    raise SystemExit("NexaDevFastList generic host must remain free of AnyView")

row_closure, _, _ = region("row: { index, sectionIndex, itemIndex in", "onMove:")
if "NexaDevFastListRowContent(" not in row_closure:
    raise SystemExit("production FastList row closure must use NexaDevFastListRowContent")
row_boundary, _, _ = region(
    "private struct NexaDevFastListRowContent:", "@MainActor\nprivate struct NexaDevNavigationBackGestureProbe"
)
if "NexaDevNodeList(" in row_boundary:
    raise SystemExit("FastList row boundary reaches the dynamic NexaDevNodeList renderer")
if "NexaDevFastListRowDiagnostic(nodes: nodes, identity: identity)" not in row_boundary:
    raise SystemExit("FastList row boundary must fail closed with a row diagnostic")
if "AnyView" in renderer:
    raise SystemExit("general Dev renderer regressed: NexaDevRenderer.swift contains AnyView")
if "struct NexaDevDynamicNode: View" not in renderer:
    raise SystemExit("general Dev rendering must dispatch through the concrete NexaDevDynamicNode host")
print("PASS: typed-row prototype typechecks and contains no AnyView.")
print("PASS: production FastList host and row composition are concrete, and unsupported rows fail closed.")
PY
