#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

python3 - runtime/ios/NexaDevRenderer.swift <<'PY'
from pathlib import Path
import re
import sys

renderer_path = Path(sys.argv[1])
renderer = renderer_path.read_text()

def region(start: str, end: str) -> str:
    begin = renderer.index(start)
    finish = renderer.index(end, begin)
    return renderer[begin:finish]

predicate = region(
    "private func nexaDevFastListTypedSubsetSupports(",
    "\n@MainActor\nstruct NexaDevNodeList",
)
typed_path = region(
    "private struct NexaDevFastListTypedNodeList: View",
    "\n@MainActor\nprivate struct NexaDevNavigationBackGestureProbe",
)
row_closure = region(
    "row: { index, sectionIndex, itemIndex in",
    "onMove:",
)

if "AnyView" in typed_path:
    raise SystemExit("typed FastList subset regressed: its renderer contains AnyView")
for required in (
    "case .text:",
    "case .button:",
    "case .textInput:",
    "case .layout:",
    "case .viewInsets:",
    "case .safeAreaInset:",
    "case .scrollHeader:",
    "case .appearance:",
    "case .ifNode:",
    "case .spacer:",
    "case .divider:",
    "case .shape:",
    "case .progressBar:",
    "case .progressRing:",
    "case .icon:",
    "case .systemIcon:",
    "case .fontIcon:",
    "case .linearGradient:",
    "case .switchNode:",
    "case .slider:",
    "case .segmentedControl:",
    "case .picker:",
    "case .pickerDate:",
    "case .forEach:",
    "case .selectionScope:",
    "case .nativeComponentCall:",
    "case .contentUnavailable:",
    "case .link:",
    "case .accessibility:",
    "case .sharedTransition:",
    "case .image:",
    "case .whenNode:",
    "hasOnlyFields(fields, keys: [NexaDevTextProperty.value, NexaDevTextProperty.style])",
    "\"effects\", \"reveal\", \"number_flow\"",
    "effects.values.allSatisfy({ $0 is NSNull })",
    "effects.keys.allSatisfy(inertTextEffectKeys.contains)",
    "for key in [\"reveal\", \"number_flow\"]",
    "NexaDevButtonProperty.accessibilityLabel",
    "NexaDevButtonProperty.actions",
    "case .textInput:",
    "\"state\", \"placeholder\", \"max_length\", \"on_change\", \"on_focus\", \"focused\"",
    "NexaDevLayoutProperty.children",
    "\"alignment\"",
    "\"transition_animation\"",
    "return hasOnlyFields(style, keys: keys)",
    "NexaDevLayoutKind.column",
    "NexaDevLayoutKind.row",
    "NexaDevLayoutKind.stack",
    "default:\n            // Built-ins without typed row renderers are rejected by the row",
    "return false",
):
    if required not in predicate:
        raise SystemExit(f"typed FastList eligibility lost required guard: {required!r}")

for required in (
    "NexaDevNodeRevisionView",
    "renderTextInput(fields)",
    "store.withNodeEvaluation",
    "NexaTextPrimitive",
    "nexaDevNumberExpression(style[\"opacity\"]",
    "NexaRowPrimitive",
    "NexaColumnPrimitive",
    "NexaStackPrimitive",
    "renderViewInsets(fields)",
    "renderSafeAreaInset(fields)",
    "renderScrollHeader(fields)",
    "renderAppearance(fields)",
    "renderSpacer(fields)",
    "renderDivider(fields)",
    "renderShape(fields)",
    "renderProgressBar(fields)",
    "renderProgressRing(fields)",
    "renderIcon(fields)",
    "renderSystemIcon(fields)",
    "renderFontIcon(fields)",
    "renderLinearGradient(fields)",
    "renderSwitch(fields)",
    "renderSlider(fields)",
    "renderSegmentedControl(fields)",
    "renderPicker(fields)",
    "renderDatePicker(fields)",
    "renderForEach(fields)",
    "renderSelectionScope(fields)",
    "renderNativeComponent(fields)",
    "renderContentUnavailable(fields)",
    "renderLink(fields)",
    "renderAccessibility(fields)",
    "renderSharedTransition(fields)",
    "renderImage(fields)",
    "renderWhen(fields)",
    "NexaAssetImagePrimitive(",
    "NexaRemoteImagePrimitive(",
    "NexaImagePlaceholderPrimitive(",
    "cachedStaticWhenCaseBodies(",
    "NexaDividerPrimitive",
    "NexaProgressBarPrimitive",
    "NexaProgressRingPrimitive",
    "store.perform(actions, scope: scope, locals: locals)",
):
    if required not in typed_path:
        raise SystemExit(f"typed FastList renderer lost required behavior: {required!r}")

if "NexaDevFastListRowContent(" not in row_closure:
    raise SystemExit("production FastList rows no longer enter the typed eligibility boundary")
if "nexaDevFastListTypedSubsetSupports(nodes, store: store)" not in typed_path:
    raise SystemExit("FastList row boundary no longer checks typed-subset eligibility")
row_boundary = region(
    "private struct NexaDevFastListRowContent:",
    "@MainActor\nprivate struct NexaDevNavigationBackGestureProbe",
)
if "NexaDevNodeList(" in row_boundary:
    raise SystemExit("FastList rows must not fall back into the dynamic NexaDevNodeList renderer")
if "NexaDevFastListRowDiagnostic(nodes: nodes, identity: identity)" not in row_boundary:
    raise SystemExit("unsupported FastList rows must fail closed with a row diagnostic")
if "func childNodes(_ fields: [String: Any], _ key: String) -> [Any]?" not in predicate:
    raise SystemExit("typed row eligibility must validate child arrays instead of treating malformed arrays as empty")
if "as? [Any] ?? []" in predicate:
    raise SystemExit("typed row eligibility must reject missing or malformed child arrays")
if "NexaDevPluginBridge.renderComponent(" not in typed_path or ".unsupported = rendered" not in typed_path:
    raise SystemExit("typed plugin rows must use the generated concrete view slot and preserve unsupported diagnostics")

catalog = Path("crates/nexa-ir/src/ui_semantics.rs").read_text()
node_catalog = catalog.split("define_kind_catalog! {\n    NodeKind {", 1)[1].split("\n    }", 1)[0]
builtins = re.findall(r'=> \("([^"]+)", "([^"]+)"', node_catalog)
# Grouped case labels (``case .a, .b:`` incl. continuation lines) count for
# every listed kind.
predicate_cases = set()
in_case_label = False
for line in predicate.splitlines():
    stripped = line.strip()
    if stripped.startswith("case "):
        in_case_label = True
    if in_case_label:
        predicate_cases.update(re.findall(r"\.([A-Za-z]+)\b", stripped))
        if stripped.endswith(":"):
            in_case_label = False
typed_kinds = {swift for _, swift in builtins if swift in predicate_cases}
rejected_kinds = {swift for _, swift in builtins if swift not in typed_kinds}
if not builtins or len(typed_kinds) + len(rejected_kinds) != len(builtins):
    raise SystemExit("could not account for every built-in kind in the FastList eligibility decision")
if "default:\n            // Built-ins without typed row renderers are rejected by the row" not in predicate:
    raise SystemExit("all untyped built-in kinds must be rejected explicitly by the FastList eligibility boundary")

# Kinds that genuinely cannot be typed in a FastList row fail closed with a
# row diagnostic instead of falling back to any dynamic renderer. New catalog
# kinds must be typed or added here explicitly with justification.
fail_closed_kinds = {
    "appBottomBar",      # screen-level tab container
    "canvas",            # imperative Canvas draw-op resolution path
    "fastList",          # nested virtualized list inside a row
    "navigationSplitView",  # screen-level container
    "navigationStack",   # screen-level container
    "pagePager",         # page content uses the general node renderer internally
}
if rejected_kinds != fail_closed_kinds:
    raise SystemExit(
        "FastList typed coverage drift: rejected kinds "
        f"{sorted(rejected_kinds)} != documented fail-closed set {sorted(fail_closed_kinds)}"
    )

# The general Dev renderer must stay free of type-erased views: dynamic
# dispatch goes through the concrete NexaDevDynamicNode host.
renderer = Path("runtime/ios/NexaDevRenderer.swift").read_text()
if "AnyView" in renderer:
    raise SystemExit("general Dev renderer regressed: NexaDevRenderer.swift contains AnyView")
for required_general in (
    "struct NexaDevDynamicNode: View",
    "func firstHalfContent(",
    "func secondHalfContent(",
    "struct NexaDevPressableNodeView: View",
    "struct NexaDevScreenContentView: View",
    "struct NexaDevNavigationStackHostView<RootContent: View, ScreenContent: View>: View",
    "nexaDevEffectiveBoolDefault",
):
    if required_general not in renderer:
        raise SystemExit(f"general typed Dev renderer lost required composition: {required_general!r}")

print(f"PASS: FastList rows enter typed composition for {len(typed_kinds)} built-in kinds and fail closed with a diagnostic for {len(rejected_kinds)} untyped kinds.")
print("PASS: the production FastList row boundary has no NexaDevNodeList fallback and malformed child arrays are rejected.")
if rejected_kinds:
    print("UNSUPPORTED BUILT-IN ROW KINDS: " + ", ".join(sorted(rejected_kinds)))
PY
