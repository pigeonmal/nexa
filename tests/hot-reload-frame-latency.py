#!/usr/bin/env python3
"""Generate the large reload project and measure one visible edit class."""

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


def generate(project):
    sources = project / "sources"
    sources.mkdir(exist_ok=True)
    (project / "Probe.nx").write_text(
        'import "ProbeFunction.nx"\n'
        'component ProbeLabel(label: String) { Text(label) }\n'
        'screen Probe {\n'
        '    Column(gap: 12) {\n'
        '        Text("Text 0")\n'
        '        ProbeLabel(label: "Property 0")\n'
        '        Text(probeValue())\n'
        '        NavigationLink(destination: LoadMenu) { Text("Open load") }\n'
        '    }\n'
        '}\n'
    )
    (project / "ProbeFunction.nx").write_text(
        'fn probeValue() -> String { return "Function 0" }\n'
    )
    imports = ['import "Probe.nx"']
    menu = []
    for group in range(100):
        name = f"Load{group:03}"
        route_imports = []
        calls = []
        for offset in range(10):
            component = f"Bench{group:03}_{offset}"
            route_imports.append(f'import "{component}.nx"')
            calls.append(f"        {component}()")
            body = "\n".join(f'        Text("{component} item {index}")' for index in range(10))
            (sources / f"{component}.nx").write_text(
                f"component {component}() {{\n    Column(gap: 2) {{\n{body}\n    }}\n}}\n"
            )
        (sources / f"{name}.nx").write_text(
            "\n".join(route_imports) + f"\nscreen {name} {{\n    Column(gap: 2) {{\n"
            + "\n".join(calls) + "\n    }\n}\n"
        )
        imports.append(f'import "sources/{name}.nx"')
        menu.append(f'        NavigationLink(destination: {name}) {{ Text("{name}") }}')
    (project / "App.nx").write_text(
        "\n".join(imports) + "\nscreen LoadMenu {\n    ScrollView {\n"
        + "\n".join(menu) + "\n    }\n}\n"
        + "app ReloadBenchmark { NavigationStack(root: Probe) }\n"
    )


def measure(project, case, platforms, count, warmup):
    file, marker = CASES[case]
    path = project / file
    log = project / "dev.log"
    all_samples = {platform: [] for platform in platforms}
    previous = 0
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
                if time.monotonic_ns() - started > 15_000_000_000:
                    raise RuntimeError(f"Timed out on {case} {revision}, received {list(frames)}")
                line = stream.readline()
                if not line:
                    time.sleep(0.001)
                    continue
                frame = FRAME.match(line)
                fallback = PRESENTED.match(line) if frame is None else None
                if frame is None and fallback is None:
                    continue
                platform = (frame or fallback)[1]
                if platform not in platforms:
                    continue
                elapsed = (time.monotonic_ns() - started) / 1_000_000
                frames[platform] = {
                    "revision": (frame or fallback)[2],
                    "saveToFrameMs": elapsed,
                    "eventToFrameMs": float(frame[3]) if frame else None,
                    "compileMs": float(frame[4]) if frame else None,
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
    (project / f"latency-{case}.json").write_text(json.dumps(result, indent=2) + "\n")
    for platform, summary in result.items():
        print(f"{platform} {case} save-to-frame p95 {summary['p95Ms']:.1f} ms")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--platform", choices=("ios", "android", "all"))
    parser.add_argument("--samples", type=int, default=50)
    parser.add_argument("--warmup", type=int, default=5)
    options = parser.parse_args()
    if options.case is None:
        generate(options.project)
        return
    if options.samples < 1 or options.warmup < 0 or options.platform is None:
        parser.error("measurement requires a platform, at least one sample, and nonnegative warmup")
    platforms = {"ios": ("iOS",), "android": ("Android",), "all": ("iOS", "Android")}
    measure(options.project, options.case, platforms[options.platform], options.samples, options.warmup)


if __name__ == "__main__":
    main()
