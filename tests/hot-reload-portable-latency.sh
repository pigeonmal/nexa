#!/usr/bin/env bash
# Pure-portable variant of hot-reload-large-latency.sh (Phase 8, Track 3):
# identical measurement mechanics (tests/lib/hot_reload.sh +
# hot-reload-frame-latency.py --case), only project generation differs
# (tests/portable-large-project.py: builtin nodes only, negotiates
# program_delta_v1 instead of the Dev IR fallback).
set -euo pipefail

if [[ $# -ne 3 ]]; then
    echo "usage: hot-reload-portable-latency.sh <nexa> <ios|android> <new-project-dir>" >&2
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
python3 "$script_dir/portable-large-project.py" "$project"
# Pin arm64: destination-less iOS dev builds may select x86_64 under
# Xcode 27.2 while the simulator framework slice is arm64-only.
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
python3 "$script_dir/hot-reload-frame-latency.py" "$project" >/dev/null || true
# NOTE: frame-latency.py with no --case regenerates the component project;
# undo that by regenerating the portable variant (generation only).
python3 "$script_dir/portable-large-project.py" "$project"
if [[ "$platform" != android ]]; then
    hr_ensure_screenshot_tool
fi
HR_PLATFORM=$platform
hr_start_dev
hr_wait_for_log "Watching .nx sources." 900
label=iOS
if [[ "$platform" == android ]]; then label=Android; fi
hr_wait_for_log "Nexa $label dev runtime connected." 60
# Portable iOS never emits FramePresented (no fence arming); accept the
# baseline ack line as the readiness signal there.
if ! grep -Fq "Nexa $label dev runtime presented frame" "$HR_LOG"; then
    hr_wait_for_log "Nexa $label dev runtime applied module 0" 60 ||     hr_wait_for_log "Nexa $label dev runtime presented frame" 60
fi
grep -Ei "portable|program_delta|Dev IR|baseline" "$HR_LOG" | tail -20 || true
if grep -Fq "portable dev baseline unavailable" "$HR_LOG"; then
    echo "ERROR: portable baseline unavailable; Dev IR fallback would invalidate this run" >&2
    exit 1
fi

samples=${NEXA_RELOAD_SAMPLES:-50}
warmup=${NEXA_RELOAD_WARMUP:-5}
token_base=0
for edit in text property function; do
    python3 "$script_dir/portable-frame-latency.py" "$project" \
        --case "$edit" --platform "$platform" --samples "$samples" --warmup "$warmup" \
        --token-base "$token_base"
    token_base=$((token_base + samples + warmup))
    final=$((samples + warmup))
    case "$edit" in
        text) visible="Text $final" ;;
        property) visible="Property $final" ;;
        function)
            # probeValue() runs from the "Go" Button action (render-position
            # calls are outside the portable slice); tap it so the mutated
            # function result becomes the visible label. Best-effort: the
            # latency JSON is already recorded from the frame-ack stream.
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
    if ! hr_wait_for_visible_text "$visible" 30 fast; then
        echo "WARNING: post-case visible check missed for $edit ($visible); latency JSON already recorded" >&2
    fi
done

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
