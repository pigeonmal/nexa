#!/usr/bin/env python3
"""Show live Android HWUI frame throughput for Bouncing Balls Benchmark."""

from __future__ import annotations

import argparse
import re
import subprocess
import time


DEFAULT_DEVICE = "adb-BM7HS4WWC6X4CEXO-Ka9AXS._adb-tls-connect._tcp"
DEFAULT_PACKAGE = "dev.nexa.bouncingballsbenchmark"
FRAME_COUNT = re.compile(r"^Total frames rendered:\s*(\d+)", re.MULTILINE)


def adb(device: str, *args: str) -> str:
    result = subprocess.run(
        ["adb", "-s", device, *args],
        check=True,
        capture_output=True,
        text=True,
        timeout=15,
    )
    return result.stdout


def read_frame_count(device: str, package: str) -> int:
    output = adb(device, "shell", "dumpsys", "gfxinfo", package)
    match = FRAME_COUNT.search(output)
    if match is None:
        raise RuntimeError(
            f"Android did not report a rendered-frame counter for {package}. "
            "Make sure the app is installed and visible."
        )
    return int(match.group(1))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--device",
        default=DEFAULT_DEVICE,
        help="ADB serial to monitor (defaults to the connected benchmark phone)",
    )
    parser.add_argument("--package", default=DEFAULT_PACKAGE)
    parser.add_argument(
        "--interval",
        type=float,
        default=1.0,
        help="seconds between readings (default: 1)",
    )
    args = parser.parse_args()
    if args.interval <= 0:
        parser.error("--interval must be greater than zero")

    state = adb(args.device, "get-state").strip()
    if state != "device":
        raise SystemExit(f"ADB device {args.device!r} is not ready (state: {state}).")

    # Reset only Android's per-process rendering counters, not app data.
    adb(args.device, "shell", "dumpsys", "gfxinfo", args.package, "reset")
    previous_count = read_frame_count(args.device, args.package)
    previous_time = time.monotonic()
    print(f"Live rendered FPS for {args.package} on {args.device} (Ctrl-C to stop)")

    try:
        while True:
            time.sleep(args.interval)
            now = time.monotonic()
            current_count = read_frame_count(args.device, args.package)
            elapsed = now - previous_time
            frame_delta = max(0, current_count - previous_count)
            fps = frame_delta / elapsed
            print(
                f"\r{fps:6.1f} FPS  ({frame_delta:3d} frames / {elapsed:4.2f}s)",
                end="",
                flush=True,
            )
            previous_count = current_count
            previous_time = now
    except KeyboardInterrupt:
        print()


if __name__ == "__main__":
    main()
