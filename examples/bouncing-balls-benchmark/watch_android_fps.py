#!/usr/bin/env python3
"""Capture live Android frame and process metrics for Bouncing Balls Benchmark."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import time
from datetime import datetime, timezone
from pathlib import Path


DEFAULT_DEVICE = "adb-BM7HS4WWC6X4CEXO-Ka9AXS._adb-tls-connect._tcp"
DEFAULT_PACKAGE = "dev.nexa.bouncingballsbenchmark"
FRAME_COUNT = re.compile(r"^Total frames rendered:\s*(\d+)", re.MULTILINE)
PERCENTILE = re.compile(r"^(50|95)th percentile:\s*([0-9.]+)ms", re.MULTILINE)
ALLOC_RATE = re.compile(r"uiAllocKbPerSecond=([0-9.]+)")


def adb(device: str, *args: str) -> str:
    result = subprocess.run(
        ["adb", "-s", device, *args],
        check=True,
        capture_output=True,
        text=True,
        timeout=15,
    )
    return result.stdout


def read_frame_data(device: str, package: str) -> tuple[int, float | None, float | None]:
    output = adb(device, "shell", "dumpsys", "gfxinfo", package)
    count_match = FRAME_COUNT.search(output)
    if count_match is None:
        raise RuntimeError(
            f"Android did not report rendered frames for {package}. "
            "Make sure the app is installed and visible."
        )
    percentiles = {int(percentile): float(value) for percentile, value in PERCENTILE.findall(output)}
    return int(count_match.group(1)), percentiles.get(50), percentiles.get(95)


def read_process_counters(device: str, pid: int) -> tuple[int, int]:
    output = adb(device, "shell", "cat", f"/proc/{pid}/stat", f"/proc/{pid}/statm")
    lines = output.splitlines()
    if len(lines) < 2:
        raise RuntimeError(f"Android did not return process counters for PID {pid}")
    stat_end = lines[0].rfind(")")
    if stat_end < 0:
        raise RuntimeError(f"Cannot parse /proc/{pid}/stat")
    fields = lines[0][stat_end + 1 :].split()
    if len(fields) <= 12:
        raise RuntimeError(f"/proc/{pid}/stat did not contain CPU counters")
    cpu_ticks = int(fields[11]) + int(fields[12])
    resident_pages = int(lines[1].split()[1])
    return cpu_ticks, resident_pages


def read_dev_ui_allocation_rate(device: str, pid: int) -> float | None:
    output = adb(
        device,
        "shell",
        "logcat",
        "-d",
        f"--pid={pid}",
        "-t",
        "25",
        "-s",
        "NexaDevPerformance:I",
    )
    matches = ALLOC_RATE.findall(output)
    return float(matches[-1]) if matches else None


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--device", default=DEFAULT_DEVICE, help="ADB serial")
    parser.add_argument("--package", default=DEFAULT_PACKAGE)
    parser.add_argument("--mode", choices=("dev", "aot"), required=True, help="build being measured")
    parser.add_argument("--ball-count", type=int, required=True, help="visible circle count")
    parser.add_argument("--interval", type=float, default=1.0, help="seconds between readings")
    parser.add_argument("--duration", type=float, default=0.0, help="stop after this many seconds; 0 runs until Ctrl-C")
    parser.add_argument("--output", type=Path, help="write the captured samples to this JSON file")
    args = parser.parse_args()
    if args.interval <= 0:
        parser.error("--interval must be greater than zero")
    if args.duration < 0:
        parser.error("--duration cannot be negative")
    if args.ball_count < 1:
        parser.error("--ball-count must be at least one")

    if adb(args.device, "get-state").strip() != "device":
        raise SystemExit(f"ADB device {args.device!r} is not ready")
    pid_output = adb(args.device, "shell", "pidof", args.package).strip()
    if not pid_output:
        raise SystemExit(f"{args.package} is not running on {args.device}")
    pid = int(pid_output.split()[0])
    ticks_per_second = int(adb(args.device, "shell", "getconf", "CLK_TCK").strip())
    page_size = int(adb(args.device, "shell", "getconf", "PAGE_SIZE").strip())

    # Reset only the app's Android frame counters; the application data stays untouched.
    adb(args.device, "shell", "dumpsys", "gfxinfo", args.package, "reset")
    previous_frames, _, _ = read_frame_data(args.device, args.package)
    previous_cpu_ticks, _ = read_process_counters(args.device, pid)
    previous_time = time.monotonic()
    capture_started = previous_time
    started_at = datetime.now(timezone.utc).isoformat()
    samples: list[dict[str, object]] = []
    print(f"Live metrics: {args.package} on {args.device} (Ctrl-C to stop)")

    try:
        while True:
            time.sleep(args.interval)
            now = time.monotonic()
            elapsed = now - previous_time
            frame_count, p50_ms, p95_ms = read_frame_data(args.device, args.package)
            cpu_ticks, resident_pages = read_process_counters(args.device, pid)
            allocation_rate = read_dev_ui_allocation_rate(args.device, pid)
            frame_delta = max(0, frame_count - previous_frames)
            has_new_frames = frame_delta > 0
            captured_p50 = p50_ms if has_new_frames else None
            captured_p95 = p95_ms if has_new_frames else None
            rendered_fps = round(frame_delta / elapsed, 2) if has_new_frames else None
            sample: dict[str, object] = {
                "timestamp": datetime.now(timezone.utc).isoformat(),
                "intervalSeconds": round(elapsed, 3),
                "renderedFps": rendered_fps,
                # gfxinfo percentiles describe all frames since the initial reset.
                "frameTimeP50MsSinceReset": captured_p50,
                "frameTimeP95MsSinceReset": captured_p95,
                "frameCounterAdvanced": has_new_frames,
                "processCpuPercent": round((cpu_ticks - previous_cpu_ticks) / ticks_per_second / elapsed * 100.0, 2),
                "residentMemoryMb": round(resident_pages * page_size / 1_000_000.0, 2),
                "devUiThreadAllocatedKbPerSecond": allocation_rate,
            }
            samples.append(sample)
            allocation_text = f"{allocation_rate:.0f} KB/s UI allocations" if allocation_rate is not None else "Dev allocation counter off"
            fps_text = f"{rendered_fps:6.1f} FPS" if rendered_fps is not None else "     -- FPS"
            percentile_text = (
                f"p50 {captured_p50:5.1f} ms  p95 {captured_p95:5.1f} ms"
                if captured_p50 is not None and captured_p95 is not None
                else "frame percentiles unavailable"
            )
            print(
                f"{fps_text}  "
                f"{percentile_text}  "
                f"CPU {sample['processCpuPercent']:5.1f}%  "
                f"RSS {sample['residentMemoryMb']:6.1f} MB  {allocation_text}"
            )
            previous_frames = frame_count
            previous_cpu_ticks = cpu_ticks
            previous_time = now
            if args.duration and now - capture_started >= args.duration:
                break
    except KeyboardInterrupt:
        pass
    finally:
        if args.output is not None:
            report = {
                "format": 1,
                "package": args.package,
                "platform": "android",
                "mode": args.mode,
                "ballCount": args.ball_count,
                "device": args.device,
                "pid": pid,
                "capturedAt": started_at,
                "intervalSeconds": args.interval,
                "framePercentileScope": "cumulative since gfxinfo reset",
                "residentMemoryMetric": "Linux /proc/<pid>/statm RSS",
                "allocationMetricScope": "DevRuntime UI thread only; null when performance HUD is disabled",
                "samples": samples,
            }
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(json.dumps(report, indent=2) + "\n")
            print(f"Saved {args.output}")


if __name__ == "__main__":
    main()
