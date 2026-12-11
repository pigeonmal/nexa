#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 3 ]]; then
    echo "usage: hot-reload-large-latency.sh <nexa> <ios|android|all> <new-project-dir>" >&2
    exit 2
fi

nexa=$1
platform=$2
project="$(python3 -c 'from pathlib import Path; import sys; print(Path(sys.argv[1]).resolve())' "$3")"
script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
source "$script_dir/lib/hot_reload.sh"
case "$platform" in
    ios|android) platforms=("$platform") ;;
    all) platforms=(ios android) ;;
    *) echo "unknown platform: $platform" >&2; exit 2 ;;
esac
export NEXA_DEV_FRAME_FENCE=1

hr_init "$nexa" "${platforms[0]}" "$project" "$project/dev.log" ReloadBenchmark
python3 "$script_dir/hot-reload-frame-latency.py" "$project"
if [[ "$platform" != android ]]; then
    hr_ensure_screenshot_tool
fi
HR_PLATFORM=$platform
hr_start_dev
hr_wait_for_log "Watching .nx sources." 900
for target in "${platforms[@]}"; do
    HR_PLATFORM=$target
    label=iOS
    if [[ "$target" == android ]]; then label=Android; fi
    hr_wait_for_log "Nexa $label dev runtime connected." 60
    hr_wait_for_log "Nexa $label dev runtime presented frame" 60
done

samples=${NEXA_RELOAD_SAMPLES:-50}
warmup=${NEXA_RELOAD_WARMUP:-5}
for edit in text property function; do
    python3 "$script_dir/hot-reload-frame-latency.py" "$project" \
        --case "$edit" --platform "$platform" --samples "$samples" --warmup "$warmup"
    case "$edit" in
        text) visible=Text ;;
        property) visible=Property ;;
        function) visible=Function ;;
    esac
    for target in "${platforms[@]}"; do
        HR_PLATFORM=$target
        hr_wait_for_visible_text "$visible $((samples + warmup))" 30 fast
    done
done

python3 - "$project" "${NEXA_RELOAD_BUDGET_MS:-100}" <<'PY'
import json
from pathlib import Path
import sys

project, budget = Path(sys.argv[1]), float(sys.argv[2])
for path in sorted(project.glob("latency-*.json")):
    for platform, result in json.loads(path.read_text()).items():
        if result["p95Ms"] >= budget:
            print(f"{platform} {path.stem} exceeded the {budget:g} ms p95 budget", file=sys.stderr)
            sys.exit(1)
PY
