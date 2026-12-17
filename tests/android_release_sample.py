#!/usr/bin/env python3
"""Convert a saved Android Release Perfetto workload into one evidence sample.

The sidecar uses trace-clock nanoseconds: workloadStartNs, workloadEndNs,
steadyStartNs, steadyEndNs and taps: [{inputNs, surfaceFrameToken}]. Obtain
each tap token independently by verifying the rendered expected state and the
FrameTimeline flow. This tool cannot authenticate capture or UI parity.

FrameTimeline: https://perfetto.dev/docs/data-sources/frametimeline
Frame latency uses app frame start to SurfaceFlinger display completion, not
app submission. This tool never launches, installs, or captures an app.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import statistics
from pathlib import Path


PRESENTED = {"On-time Present", "Early Present", "Late Present"}
DROPPED = "Dropped Frame"


def percentile(values, percent):
    return sorted(values)[(len(values) * percent + 99) // 100 - 1]


def workload_bounds(sidecar):
    if not isinstance(sidecar, dict) or sidecar.get("parityPassed") is not True:
        raise ValueError("capture must include independently checked UI/state parity")
    keys = ("workloadStartNs", "steadyStartNs", "steadyEndNs", "workloadEndNs")
    bounds = tuple(sidecar.get(key) for key in keys)
    if any(type(value) is not int or not 0 <= value < 2**63 for value in bounds):
        raise ValueError("capture bounds must be nonnegative trace-clock nanoseconds")
    start, steady_start, steady_end, end = bounds
    if not start < steady_start < steady_end < end or end - start < 1_000_000_000:
        raise ValueError("steady window must lie within a workload of at least one second")
    return bounds


def summarize(sidecar, frames, cpu_ns, memory, trace_sha256, display_present):
    start, steady_start, steady_end, end = workload_bounds(sidecar)
    if type(cpu_ns) is not int or cpu_ns <= 0:
        raise ValueError("no scheduler CPU evidence in workload window")
    presented = {}
    displays = set()
    tokens = set()
    durations = []
    jank = 0
    for row in frames:
        token, display, ts, duration, kind, present = (
            row[key] for key in ("token", "display", "ts", "duration", "jank", "present")
        )
        if (type(token) is not int or token <= 0 or token in tokens
                or type(ts) is not int or type(duration) is not int or duration <= 0
                or not start <= ts < ts + duration <= end):
            raise ValueError("invalid or duplicate app frame; select one exact surface and capture window")
        tokens.add(token)
        if (not isinstance(kind, str) or not kind.strip() or kind == "Unspecified"
                or present not in PRESENTED | {DROPPED}):
            raise ValueError("inconclusive frame classification")
        if present in PRESENTED:
            display_ns = display_present.get(display)
            if (type(display) is not int or display <= 0 or type(display_ns) is not int
                    or not ts + duration <= display_ns <= end):
                raise ValueError("presented application frame has no corresponding SurfaceFlinger presentation")
            displays.add(display)
            presented[token] = display_ns
            durations.append(display_ns - ts)
        jank += int(present == DROPPED or kind != "None")
    if len(displays) < 30:
        raise ValueError("fewer than 30 distinct presented display frames")

    workload_memory = []
    steady_memory = []
    memory_timestamps = set()
    for row in memory:
        ts, value = row["ts"], row["bytes"]
        if (type(ts) is not int or ts in memory_timestamps or not start <= ts <= end
                or type(value) not in (int, float) or not 0 < value <= 2**63
                or not math.isfinite(value)):
            raise ValueError("invalid or duplicate RSS sample")
        memory_timestamps.add(ts)
        workload_memory.append(value)
        if steady_start <= ts <= steady_end:
            steady_memory.append(value)
    if len(steady_memory) < 5 or len(workload_memory) < 10:
        raise ValueError("insufficient RSS samples; enable periodic process stats")

    taps = sidecar.get("taps")
    if not isinstance(taps, list) or not taps:
        raise ValueError("no independently matched tap-to-presented-frame pairs")
    seen_tokens = set()
    seen_inputs = set()
    seen_presents = set()
    latencies = []
    for tap in taps:
        if not isinstance(tap, dict):
            raise ValueError("invalid tap evidence")
        token, input_ns = tap.get("surfaceFrameToken"), tap.get("inputNs")
        if (type(token) is not int or type(input_ns) is not int or token in seen_tokens
                or input_ns in seen_inputs or token not in presented
                or presented[token] in seen_presents or not start <= input_ns < presented[token]):
            raise ValueError("tap does not match a unique later presented frame in the workload")
        seen_tokens.add(token)
        seen_inputs.add(input_ns)
        seen_presents.add(presented[token])
        latencies.append(presented[token] - input_ns)
    return {
        "traceSha256": trace_sha256, "captureErrors": 0, "parity": True,
        "frameP95Ms": percentile(durations, 95) / 1e6,
        "frameP99Ms": percentile(durations, 99) / 1e6,
        "presentedFps": len(displays) * 1e9 / (end - start),
        "jankPct": jank * 100 / len(tokens),
        "cpuMsPerSec": cpu_ns * 1e3 / (end - start),
        "steadyRamMiB": statistics.median(steady_memory) / 1048576,
        "peakRamMiB": max(workload_memory) / 1048576,
        "tapToFrameMs": percentile(latencies, 95) / 1e6,
    }


def sql_literal(value):
    if not value.strip() or "\0" in value:
        raise ValueError("package and layer must be nonempty exact names")
    return "'" + value.replace("'", "''") + "'"


def query_workload(query, sidecar, package, layer):
    start, _, _, end = workload_bounds(sidecar)
    if query("SELECT 1 FROM stats WHERE severity IN ('error','data_loss') AND value>0 LIMIT 1"):
        raise ValueError("trace has error/data loss; not comparable")
    trace_bounds = query("SELECT start_ts, end_ts FROM trace_bounds")
    if len(trace_bounds) != 1 or not trace_bounds[0]["start_ts"] <= start < end <= trace_bounds[0]["end_ts"]:
        raise ValueError("workload bounds exceed the captured trace")
    app = sql_literal(package)
    surface = sql_literal(layer)
    frames = query(f"""SELECT a.upid, surface_frame_token AS token, display_frame_token AS display,
        a.ts, a.dur AS duration, jank_type AS jank, present_type AS present
        FROM actual_frame_timeline_slice a JOIN process p USING(upid)
        WHERE p.name={app} AND layer_name={surface} AND a.ts>={start} AND a.ts<{end}""")
    upids = {frame["upid"] for frame in frames}
    if len(upids) != 1 or None in upids:
        raise ValueError("exact package and layer must identify one live app process")
    upid = int(upids.pop())
    sf = query(f"""SELECT a.display_frame_token AS token, a.ts+a.dur AS present_ns,
        a.dur AS duration, a.present_type AS present
        FROM actual_frame_timeline_slice a JOIN process p USING(upid)
        WHERE p.name IN ('surfaceflinger','/system/bin/surfaceflinger')
          AND (a.surface_frame_token=0 OR a.surface_frame_token IS NULL)
          AND a.layer_name IS NULL AND a.ts+a.dur BETWEEN {start} AND {end}""")
    expected = {frame["display"] for frame in frames if frame["present"] in PRESENTED}
    display_present = {}
    for row in sf:
        token = row["token"]
        if token not in expected:
            continue
        if token in display_present or row["present"] not in PRESENTED or row["duration"] <= 0:
            raise ValueError("ambiguous or non-presented SurfaceFlinger display frame")
        display_present[token] = row["present_ns"]
    cpu = query(f"""SELECT SUM(MIN(s.ts+s.dur,{end})-MAX(s.ts,{start})) AS nanoseconds
        FROM sched s JOIN thread t USING(utid) WHERE t.upid={upid} AND s.dur>0
        AND s.ts<{end} AND s.ts+s.dur>{start}""")[0]["nanoseconds"]
    memory = query(f"""SELECT c.ts, c.value AS bytes, c.track_id
        FROM counter c JOIN process_counter_track t ON c.track_id=t.id
        WHERE t.upid={upid} AND t.name='mem.rss' AND c.ts BETWEEN {start} AND {end}""")
    if len({row["track_id"] for row in memory}) != 1:
        raise ValueError("exactly one process RSS track is required")
    return frames, cpu, memory, display_present


def convert(trace, sidecar, package, layer):
    try:
        from perfetto.trace_processor import TraceProcessor
    except ImportError as exc:
        raise ValueError("install the optional Perfetto Trace Processor Python package") from exc
    with TraceProcessor(trace=str(trace)) as processor:
        result = query_workload(lambda sql: [vars(row) for row in processor.query(sql)],
                                sidecar, package, layer)
    with trace.open("rb") as stream:
        sha = hashlib.file_digest(stream, "sha256").hexdigest()
    frames, cpu, memory, display_present = result
    return summarize(sidecar, frames, cpu, memory, sha, display_present)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("--sidecar", type=Path, required=True)
    parser.add_argument("--package", required=True)
    parser.add_argument("--layer", required=True)
    args = parser.parse_args()
    try:
        sidecar = json.loads(args.sidecar.read_text())
        result = convert(args.trace, sidecar, args.package, args.layer)
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
