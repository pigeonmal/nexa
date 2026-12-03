#!/usr/bin/env python3
"""Attach the shared frame probe to a generated Bouncing Balls iOS host."""

from __future__ import annotations

import sys
from pathlib import Path


if len(sys.argv) != 3:
    raise SystemExit("usage: inject_ios_probe.py <generated-App.swift> <IosFrameProbe.swift>")

host_path, probe_path = map(Path, sys.argv[1:])
source = host_path.read_text()
if "NexaBallsFrameProbe.shared.start()" in source:
    raise SystemExit(f"frame probe is already injected in {host_path}")

lines = source.splitlines()
root_lines = [
    index
    for index, line in enumerate(lines)
    if "NexaBouncingBallsBenchmarkScreen()" in line or "NexaDevRuntimeRoot(" in line
]
if len(root_lines) != 1:
    raise SystemExit(f"expected one benchmark root in {host_path}, found {len(root_lines)}")

root_index = root_lines[0]
if ")" not in lines[root_index]:
    raise SystemExit(f"expected the benchmark root invocation to fit on one line: {host_path}")
lines[root_index] += ".onAppear { NexaBallsFrameProbe.shared.start() }"
host_path.write_text("\n".join(lines) + "\n\n" + probe_path.read_text())
