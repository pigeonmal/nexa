#!/usr/bin/env python3
"""Offline validator for paired physical-device Release OTA evidence.

Checks report structure and declared provenance, not capture authenticity.
Nearest-rank summaries are tails across rounds, not pooled frame percentiles.
Budget checks use P95 of paired degradation, not a difference of marginal tails.
"""
from __future__ import annotations

import argparse
import json
import math
import re
from collections import Counter
from pathlib import Path

MODES = ("aot", "otaPortable", "otaHybrid")
WORKLOAD = (
    "frameP95Ms", "frameP99Ms", "presentedFps", "jankPct", "cpuMsPerSec",
    "steadyRamMiB", "peakRamMiB", "tapToFrameMs",
)
STARTUP = ("coldStartMs",)
LIFECYCLE = ("activationToFrameMs", "rollbackToFrameMs")
GROUPS = {
    "workload": (WORKLOAD, MODES, 10),
    "startup": (STARTUP, MODES, 50),
    "activation": (("activationToFrameMs",), MODES[1:], 50),
    "rollback": (("rollbackToFrameMs",), MODES[1:], 50),
}
METRICS = WORKLOAD + STARTUP + LIFECYCLE


def number(value, where, *, zero=False, maximum=None):
    if type(value) not in (int, float):
        raise ValueError(f"{where}: expected a number")
    try:
        finite = math.isfinite(value)
    except OverflowError:
        finite = False
    if not finite or (value < 0 if zero else value <= 0) or (maximum is not None and value > maximum):
        raise ValueError(f"{where}: out-of-range number")
    return value


def object_at(value, where):
    if not isinstance(value, dict):
        raise ValueError(f"{where}: expected an object")
    return value


def text_at(value, where):
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{where}: expected a nonempty string")
    return value


def digest(value, where, length=64):
    value = text_at(value, where)
    if not re.fullmatch(rf"[0-9a-f]{{{length}}}", value) or value == "0" * length:
        raise ValueError(f"{where}: invalid hex digest")
    return value


def percentile(values, percent):
    # Integer nearest-rank avoids float rounding selecting the wrong sample.
    return sorted(values)[(len(values) * percent + 99) // 100 - 1]


def validate_policy(policy):
    policy = object_at(policy, "policy")
    required = {"vsAot": WORKLOAD + STARTUP, "vsOtaPortable": METRICS}
    if set(policy) != set(required):
        raise ValueError("policy must define vsAot and vsOtaPortable")
    for key, metrics in required.items():
        deltas = object_at(policy[key], key)
        if set(deltas) != set(metrics):
            raise ValueError(f"{key}: expected explicit deltas for {', '.join(metrics)}")
        for metric, value in deltas.items():
            number(value, f"{key}.{metric}", zero=True)
    return policy


def compare_report(report, policy):
    policy = validate_policy(policy)
    report = object_at(report, "report")
    if report.get("format") != "nexa-release-ota-parity-v1":
        raise ValueError("unexpected evidence format")
    digest(report.get("commit"), "commit", 40)
    digest(report.get("fixtureSha256"), "fixtureSha256")
    platforms = object_at(report.get("platforms"), "platforms")
    if set(platforms) != {"ios", "android"}:
        raise ValueError("report must contain both iOS and Android evidence")
    traces = set()
    summary = {}
    failures = []
    for platform in ("ios", "android"):
        platform_data = object_at(platforms[platform], platform)
        if platform_data.get("physical") is not True or platform_data.get("release") is not True:
            raise ValueError(f"{platform}: require a physical device and Release build")
        for field in ("deviceModel", "osVersion", "toolchain", "memoryMetric", "workloadId"):
            text_at(platform_data.get(field), f"{platform}.{field}")
        refresh = number(platform_data.get("refreshHz"), f"{platform}.refreshHz")
        summary[platform] = {}
        for group, (metrics, modes, minimum) in GROUPS.items():
            rounds = platform_data.get(group)
            if not isinstance(rounds, list) or len(rounds) < minimum:
                raise ValueError(f"{platform}.{group}: at least {minimum} paired rounds required")
            values = {mode: {m: [] for m in metrics} for mode in modes}
            positions = [Counter() for _ in modes]
            for i, round_data in enumerate(rounds):
                where = f"{platform}.{group}[{i}]"
                paired = object_at(round_data, where)
                order = paired.get("order")
                if (not isinstance(order, list) or len(order) != len(modes)
                        or not all(isinstance(mode, str) for mode in order)
                        or set(order) != set(modes)):
                    raise ValueError(f"{where}.order: invalid mode order")
                for position, mode in zip(positions, order, strict=True):
                    position[mode] += 1
                samples = object_at(paired.get("samples"), f"{where}.samples")
                if set(samples) != set(modes):
                    raise ValueError(f"{where}: missing or unexpected paired mode")
                for mode in modes:
                    sample = object_at(samples[mode], f"{where}.{mode}")
                    trace = digest(sample.get("traceSha256"), f"{where}.{mode}.traceSha256")
                    if trace in traces:
                        raise ValueError(f"{where}.{mode}: duplicate capture")
                    traces.add(trace)
                    if (sample.get("parity") is not True
                            or type(sample.get("captureErrors")) is not int
                            or sample["captureErrors"] != 0):
                        raise ValueError(f"{where}.{mode}: capture errors or parity not demonstrated")
                    for metric in metrics:
                        maximum = 100 if metric == "jankPct" else refresh * 1.05 if metric == "presentedFps" else None
                        value = number(sample.get(metric), f"{where}.{mode}.{metric}", zero=metric == "jankPct", maximum=maximum)
                        values[mode][metric].append(value)
                    if group == "workload" and (
                        sample["frameP95Ms"] > sample["frameP99Ms"]
                        or sample["steadyRamMiB"] > sample["peakRamMiB"]
                    ):
                        raise ValueError(f"{where}.{mode}: inconsistent percentiles or RAM samples")
            for position in positions:
                counts = [position[mode] for mode in modes]
                if max(counts) - min(counts) > 1:
                    raise ValueError(f"{platform}.{group}: balance modes across measurement positions")
            group_summary = {
                mode: {
                    metric: percentile(numbers, 5 if metric == "presentedFps" else 95)
                    for metric, numbers in series.items()
                }
                for mode, series in values.items()
            }
            degradation = {}
            for comparator, budget_name in (("aot", "vsAot"), ("otaPortable", "vsOtaPortable")):
                if comparator not in modes:
                    continue
                degradation[comparator] = {}
                for metric in metrics:
                    pairs = zip(values["otaHybrid"][metric], values[comparator][metric], strict=True)
                    deltas = [
                        before - after if metric == "presentedFps" else after - before
                        for after, before in pairs
                    ]
                    regression = percentile(deltas, 95)
                    degradation[comparator][metric] = regression
                    tolerance = policy[budget_name][metric]
                    if regression > tolerance:
                        failures.append(
                            f"{platform}.{group}.{metric}: {regression:.3f} worse than "
                            f"{comparator} (allowed {tolerance}, paired P95)"
                        )
            summary[platform][group] = {
                "pairs": len(rounds),
                "tail": group_summary,
                "pairedDegradationP95": degradation,
            }
    return summary, failures


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key {key!r}")
        result[key] = value
    return result


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("report", type=Path)
    cli.add_argument("--policy", type=Path, required=True)
    args = cli.parse_args()
    try:
        summary, failures = compare_report(
            json.loads(args.report.read_text(), object_pairs_hook=unique_object),
            json.loads(args.policy.read_text(), object_pairs_hook=unique_object),
        )
    except (ValueError, OSError) as exc:
        cli.error(str(exc))
    print(json.dumps({"summary": summary, "violations": failures}, indent=2, allow_nan=False))
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
