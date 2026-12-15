#!/usr/bin/env python3
"""Time atomic saves through the matching native frame presentation.
A delta acknowledgement alone is insufficient. Report nearest-rank percentiles
after warmup and keep the raw samples with compiler and delivery timings.
"""

import argparse
import json
import math
import os
from pathlib import Path
import re
import time

CASES = {
    "text": ("Probe.nx", "Text"),
    "property": ("Probe.nx", "Property"),
    "function": ("ProbeFunction.nx", "Function"),
}
FRAME = re.compile(
    r"^Nexa (iOS|Android) reload (\S+): first frame \d+, "
    r"file-event->frame ([\d.]+) ms, compile ([\d.]+) ms, delivery->frame ([\d.]+) ms"
)
PRESENTED = re.compile(
    r"^Nexa (iOS|Android) dev runtime presented frame \d+ for (\S+) in ([\d.]+) ms"
)
COMPILE_PHASES = re.compile(
    r"^Nexa dev compile phases: compiler (\d+) ms, localization (\d+) ms"
)


def measure(project, case, platforms, count, warmup, token_base=0):
    file, marker = CASES[case]
    path = project / file
    log = project / "dev.log"
    all_samples = {platform: [] for platform in platforms}
    previous = 0
    last_compile_ms = None
    with log.open() as stream:
        stream.seek(0, os.SEEK_END)
        for revision in range(1, count + warmup + 1):
            source = path.read_text()
            previous_marker = f'"{marker} {previous}"'
            if source.count(previous_marker) != 1:
                raise RuntimeError(f"Expected one {previous_marker} in {path}")
            temporary = path.with_suffix(".reload-tmp")
            temporary.write_text(source.replace(previous_marker, f'"{marker} {revision}"'))
            started = time.monotonic_ns()
            os.replace(temporary, path)
            previous = revision
            frames = {}
            while frames.keys() != all_samples.keys():
                if time.monotonic_ns() - started > 60_000_000_000:
                    raise RuntimeError(f"Timed out on {case} {revision}, received {list(frames)}")
                line = stream.readline()
                if not line:
                    time.sleep(0.001)
                    continue
                compile_match = COMPILE_PHASES.match(line)
                if compile_match:
                    last_compile_ms = int(compile_match[1]) + int(compile_match[2])
                    continue
                frame = FRAME.match(line)
                fallback = PRESENTED.match(line) if frame is None else None
                if frame is None and fallback is None:
                    continue
                platform = (frame or fallback)[1]
                if platform not in platforms:
                    continue
                got_token = (frame or fallback)[2]
                n = token_base + revision
                accepted = {str(n), f"dev-ios-{n + 1}", f"dev-android-{n + 1}"}
                if got_token not in accepted:
                    continue
                elapsed = (time.monotonic_ns() - started) / 1_000_000
                frames[platform] = {
                    "revision": got_token,
                    "signal": "frame" if frame else "presented",
                    "saveToFrameMs": elapsed,
                    "eventToFrameMs": float(frame[3]) if frame else None,
                    "compileMs": float(frame[4]) if frame else last_compile_ms,
                    "deliveryToFrameMs": float(frame[5] if frame else fallback[3]),
                }
            if revision > warmup:
                for platform, sample in frames.items():
                    all_samples[platform].append(sample)

    result = {}
    for platform, samples in all_samples.items():
        durations = sorted(sample["saveToFrameMs"] for sample in samples)
        result[platform] = {
            "p50Ms": durations[math.ceil(0.50 * len(samples)) - 1],
            "p95Ms": durations[math.ceil(0.95 * len(samples)) - 1],
            "maxMs": durations[-1],
            "samples": samples,
        }
    (project / f"latency-portable-{case}.json").write_text(json.dumps(result, indent=2) + "\n")
    for platform, summary in result.items():
        print(f"{platform} {case} save-to-frame p95 {summary['p95Ms']:.1f} ms")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    parser.add_argument("--case", choices=CASES, required=True)
    parser.add_argument("--platform", choices=("ios", "android", "all"), required=True)
    parser.add_argument("--samples", type=int, default=50)
    parser.add_argument("--warmup", type=int, default=5)
    parser.add_argument("--token-base", type=int, default=0,
                        help="server revision token offset before this case (cases share one dev session)")
    options = parser.parse_args()
    if options.samples < 1 or options.warmup < 0:
        parser.error("measurement requires at least one sample and nonnegative warmup")
    platforms = {"ios": ("iOS",), "android": ("Android",), "all": ("iOS", "Android")}
    measure(options.project, options.case, platforms[options.platform], options.samples, options.warmup, options.token_base)


if __name__ == "__main__":
    main()
