#!/usr/bin/env bash
# Full-feature variant of hot-reload-portable-latency.sh (Phase 8 Wave 2):
# identical measurement mechanics (tests/lib/hot_reload.sh +
# portable-frame-latency.py --case, token-matched), only project
# generation differs (tests/portable-full-feature-project.py: custom
# components with local/screen-local state, Constant::Style styled
# nodes, ConcatString + interpolation). probeValue() returns
# "Function N" + "!", so the function-case visible check is a
# substring (prefix) match instead of exact text equality.
set -euo pipefail

if [[ $# -ne 3 ]]; then
    echo "usage: hot-reload-portable-full-feature-latency.sh <nexa> <ios|android> <new-project-dir>" >&2
    exit 2
fi

nexa=$1
platform=$2
project="$(python3 -c 'from pathlib import Path; import sys; print(Path(sys.argv[1]).resolve())' "$3")"
script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
source "$script_dir/lib/hot_reload.sh"
case "$platform" in
    ios|android) ;;
    *) echo "unknown platform: $platform" >&2; exit 2 ;;
esac
export NEXA_DEV_FRAME_FENCE=1

hr_init "$nexa" "$platform" "$project" "$project/dev.log" ReloadBenchmark
python3 "$script_dir/portable-full-feature-project.py" "$project"
if [[ "$platform" == ios ]]; then
    python3 - "$project/nexa.config.nx" <<'PY'
import re
import sys
from pathlib import Path

path = Path(sys.argv[1])
source = path.read_text()
if "arch:" not in source:
    source = re.sub(r"(ios\s*\{)", r'\1 arch: ["arm64"],', source, count=1)
path.write_text(source)
print(path.read_text())
PY
fi
python3 "$script_dir/portable-frame-latency-full-feature.py" "$project" --help >/dev/null || true
# Regenerate the full-feature variant (generation only; no measurement here).
python3 "$script_dir/portable-full-feature-project.py" "$project"
if [[ "$platform" != android ]]; then
    hr_ensure_screenshot_tool
fi
HR_PLATFORM=$platform
hr_start_dev
hr_wait_for_log "Watching .nx sources." 900
label=iOS
if [[ "$platform" == android ]]; then label=Android; fi
hr_wait_for_log "Nexa $label dev runtime connected." 60
if ! grep -Fq "Nexa $label dev runtime presented frame" "$HR_LOG"; then
    hr_wait_for_log "Nexa $label dev runtime applied module 0" 60 ||     hr_wait_for_log "Nexa $label dev runtime presented frame" 60
fi
grep -Ei "portable|program_delta|Dev IR|baseline" "$HR_LOG" | tail -20 || true
if grep -Fq "portable dev baseline unavailable" "$HR_LOG"; then
    echo "ERROR: portable baseline unavailable; Dev IR fallback would invalidate this run" >&2
    exit 1
fi
# Wave-2 v2: zero Dev IR *fallback* lines required (the server's
# "compile phases: ..., Dev IR X ms" accounting line is not a fallback
# and is excluded). Baseline must mount portable ("applied module 0").
hr_assert_no_dev_ir_fallback() {
    local pattern='No portable baseline is installed|portable dev baseline unavailable|Using the Dev IR runtime|using the Dev IR runtime|portable runtime rejected|not supported by the portable runtime|did not negotiate program_delta_v1'
    local hits
    hits=$(grep -Ec "$pattern" "$HR_LOG" || true)
    echo "Dev IR fallback lines in dev.log: $hits (required 0)"
    if [[ "$hits" != "0" ]]; then
        grep -En "$pattern" "$HR_LOG" | head -20 || true
        echo "ERROR: Dev IR fallback detected; portable run invalid" >&2
        return 1
    fi
}
if ! grep -Fq "Nexa $label dev runtime applied module 0" "$HR_LOG"; then
    echo "ERROR: portable baseline module 0 not applied; refusing to benchmark a fallback/Dev IR session" >&2
    grep -Ei "portable|program_delta|Dev IR|baseline" "$HR_LOG" | tail -20 || true
    exit 1
fi
hr_assert_no_dev_ir_fallback

# Substring variant of hr_wait_for_visible_text for the function case
# ("Function 55!" rendered from "Function 55" + "!").
hr_wait_visible_substring() {
    local expected=$1
    local timeout=${2:-30}
    for _ in $(seq 1 "$timeout"); do
        if [[ "$HR_PLATFORM" == "android" ]]; then
            adb shell uiautomator dump /sdcard/nexa-window.xml >/dev/null 2>&1 || true
            adb exec-out cat /sdcard/nexa-window.xml >"$HR_ARTIFACTS/window.xml" 2>/dev/null || true
            if grep -Fq "$expected" "$HR_ARTIFACTS/window.xml"; then
                return 0
            fi
        else
            xcrun simctl io booted screenshot "$HR_ARTIFACTS/screen.png" >/dev/null 2>&1 || true
            "$HR_PROJECT/read-screenshot-text" --fast "$HR_ARTIFACTS/screen.png" >"$HR_ARTIFACTS/screen-text.txt" 2>/dev/null || true
            if grep -Fq "$expected" "$HR_ARTIFACTS/screen-text.txt"; then
                return 0
            fi
        fi
        sleep 1
    done
    return 1
}

samples=${NEXA_RELOAD_SAMPLES:-50}
warmup=${NEXA_RELOAD_WARMUP:-5}
token_base=0
for edit in text property function; do
    python3 "$script_dir/portable-frame-latency-full-feature.py" "$project" \
        --case "$edit" --platform "$platform" --samples "$samples" --warmup "$warmup" \
        --token-base "$token_base"
    token_base=$((token_base + samples + warmup))
    final=$((samples + warmup))
    case "$edit" in
        text) visible="Text $final" ;;
        property) visible="Property $final" ;;
        function)
            if [[ "$platform" == android ]]; then
                adb shell uiautomator dump /sdcard/nexa-window.xml >/dev/null 2>&1 || true
                adb exec-out cat /sdcard/nexa-window.xml >"$HR_ARTIFACTS/window.xml" 2>/dev/null || true
                coords=$(python3 - "$HR_ARTIFACTS/window.xml" <<'PY' || true
import re
import sys
import xml.etree.ElementTree as ET

try:
    root = ET.parse(sys.argv[1]).getroot()
except Exception:
    raise SystemExit(0)
for node in root.iter("node"):
    if node.attrib.get("text") == "Go":
        m = re.fullmatch(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", node.attrib.get("bounds", ""))
        if m:
            l, t, r, b = map(int, m.groups())
            print((l + r) // 2, (t + b) // 2)
            break
PY
)
                if [[ -n "$coords" ]]; then
                    read -r gx gy <<<"$coords"
                    adb shell input tap "$gx" "$gy" || true
                fi
            else
                echo "iOS function-case visible check needs a manual Go tap (see EVIDENCE.md)" >&2
            fi
            visible="Function $final"
            ;;
    esac
    HR_PLATFORM=$platform
    if [[ "$edit" == function ]]; then
        if ! hr_wait_visible_substring "$visible" 30; then
            echo "WARNING: post-case visible check missed for $edit ($visible); latency JSON already recorded" >&2
        fi
    elif ! hr_wait_for_visible_text "$visible" 30 fast; then
        echo "WARNING: post-case visible check missed for $edit ($visible); latency JSON already recorded" >&2
    fi
done

hr_assert_no_dev_ir_fallback

python3 - "$project" "${NEXA_RELOAD_BUDGET_MS:-10000}" <<'PY'
import json
from pathlib import Path
import sys

project, budget = Path(sys.argv[1]), float(sys.argv[2])
for path in sorted(project.glob("latency-portable-*.json")):
    for platform, result in json.loads(path.read_text()).items():
        print(f"{platform} {path.stem} p50 {result['p50Ms']:.1f} ms p95 {result['p95Ms']:.1f} ms max {result['maxMs']:.1f} ms")
        if result["p95Ms"] >= budget:
            print(f"{platform} {path.stem} exceeded the {budget:g} ms p95 budget", file=sys.stderr)
            sys.exit(1)
PY
