#!/usr/bin/env python3
"""Repeat Nexa audit measurements for a small, representative app set."""

from __future__ import annotations

import argparse
import json
import math
import platform
import statistics
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ("counter", "todo_app", "virtual_list", "showcase")


# key: (unit, budget class, zero is a valid measurement)
DEVICE_METRICS = {
    "tapToFrameLatencyP95Ms": ("ms", "latency", False),
    "jankyFramePercent": ("%", "latency", True),
    "gcPauseMs": ("ms", "latency", True),
    "steadyMemoryMb": ("MB", "size", False),
    "binarySizeKb": ("KB", "size", False),
}


def valid_device_metric(name: str, value: object) -> bool:
    try:
        if type(value) not in (int, float) or not math.isfinite(value):
            return False
    except OverflowError:
        return False
    if value < 0 or (value == 0 and not DEVICE_METRICS[name][2]):
        return False
    return name != "jankyFramePercent" or value <= 100


def release_fixtures(
    report: dict[str, object], label: str, failures: list[str]
) -> dict[str, object]:
    fixtures = report.get("fixtures")
    if not isinstance(fixtures, dict) or not fixtures:
        failures.append(f"{label}: missing or malformed fixtures (required in release budget mode)")
        return {}
    return fixtures


def validate_device_evidence(
    fixtures: dict[str, object], label: str, failures: list[str]
) -> None:
    for name, fixture in fixtures.items():
        median = fixture.get("median") if isinstance(fixture, dict) else None
        if not isinstance(median, dict):
            failures.append(f"{label} {name}: missing or malformed median evidence")
            continue
        metrics = median.get("deviceMetrics")
        if not isinstance(metrics, dict) or not metrics:
            failures.append(
                f"{label} {name}: missing deviceMetrics section (required in release budget mode)"
            )
            continue
        for key in DEVICE_METRICS:
            if key not in metrics:
                failures.append(f"{label} {name}: missing required device metric '{key}'")
            elif not valid_device_metric(key, metrics[key]):
                failures.append(f"{label} {name}: invalid required device metric '{key}'")


def git_revision() -> str | None:
    try:
        return subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True, stderr=subprocess.DEVNULL
        ).strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def git_worktree_dirty() -> bool | None:
    try:
        return bool(
            subprocess.check_output(
                ["git", "status", "--porcelain"],
                cwd=ROOT,
                text=True,
                stderr=subprocess.DEVNULL,
            ).strip()
        )
    except (OSError, subprocess.CalledProcessError):
        return None


def median(values: list[int]) -> int:
    return round(statistics.median(values))


def compare_against_baseline(
    current: dict[str, object],
    baseline: dict[str, object],
    latency_budget_percent: float = 5.0,
    size_budget_percent: float = 3.0,
    require_device_metrics: bool = False,
) -> list[str]:
    """Compare current benchmark results against baseline and return list of regressions."""
    regressions: list[str] = []
    if require_device_metrics:
        current_fixtures = release_fixtures(current, "current", regressions)
        baseline_fixtures = release_fixtures(baseline, "baseline", regressions)
        for missing in sorted(baseline_fixtures.keys() - current_fixtures.keys()):
            regressions.append(f"current: missing fixture '{missing}'")
        for missing in sorted(current_fixtures.keys() - baseline_fixtures.keys()):
            regressions.append(f"baseline: missing fixture '{missing}'")
        validate_device_evidence(current_fixtures, "current", regressions)
        validate_device_evidence(baseline_fixtures, "baseline", regressions)
        if regressions:
            return regressions
    else:
        current_fixtures = current.get("fixtures", {})
        baseline_fixtures = baseline.get("fixtures", {})

    for fixture_name, current_data in current_fixtures.items():
        if not isinstance(current_data, dict):
            continue
        if fixture_name not in baseline_fixtures:
            continue
        base_data = baseline_fixtures[fixture_name]
        if not isinstance(base_data, dict):
            continue
        current_median = current_data.get("median", {})
        base_median = base_data.get("median", {})
        if not isinstance(current_median, dict) or not isinstance(base_median, dict):
            continue

        # Compare compilerMicros
        curr_comp = current_median.get("compilerMicros", 0)
        base_comp = base_median.get("compilerMicros", 0)
        if isinstance(curr_comp, (int, float)) and isinstance(base_comp, (int, float)) and base_comp > 0:
            diff_pct = (curr_comp - base_comp) / base_comp * 100.0
            if diff_pct > latency_budget_percent:
                regressions.append(
                    f"{fixture_name}: compilerMicros regressed by {diff_pct:.1f}% "
                    f"(baseline {base_comp}µs -> current {curr_comp}µs, budget +{latency_budget_percent}%)"
                )

        # Compare targets: codegenMicros and generatedSourceBytes
        curr_targets = current_median.get("targets", {})
        base_targets = base_median.get("targets", {})
        if isinstance(curr_targets, dict) and isinstance(base_targets, dict):
            for target, curr_t_data in curr_targets.items():
                if target not in base_targets or not isinstance(curr_t_data, dict):
                    continue
                base_t_data = base_targets[target]
                if not isinstance(base_t_data, dict):
                    continue
                curr_codegen = curr_t_data.get("codegenMicros", 0)
                base_codegen = base_t_data.get("codegenMicros", 0)
                if isinstance(curr_codegen, (int, float)) and isinstance(base_codegen, (int, float)) and base_codegen > 0:
                    diff_pct = (curr_codegen - base_codegen) / base_codegen * 100.0
                    if diff_pct > latency_budget_percent:
                        regressions.append(
                            f"{fixture_name} ({target}): codegenMicros regressed by {diff_pct:.1f}% "
                            f"(baseline {base_codegen}µs -> current {curr_codegen}µs, budget +{latency_budget_percent}%)"
                        )

                curr_bytes = curr_t_data.get("generatedSourceBytes", 0)
                base_bytes = base_t_data.get("generatedSourceBytes", 0)
                if isinstance(curr_bytes, (int, float)) and isinstance(base_bytes, (int, float)) and base_bytes > 0:
                    diff_pct = (curr_bytes - base_bytes) / base_bytes * 100.0
                    if diff_pct > size_budget_percent:
                        regressions.append(
                            f"{fixture_name} ({target}): generatedSourceBytes regressed by {diff_pct:.1f}% "
                            f"(baseline {base_bytes} bytes -> current {curr_bytes} bytes, budget +{size_budget_percent}%)"
                        )

        # Compare runtime device metrics when available
        curr_device = current_median.get("deviceMetrics", {})
        base_device = base_median.get("deviceMetrics", {})

        if isinstance(curr_device, dict) and isinstance(base_device, dict):
            for key, (unit, budget_class, _) in DEVICE_METRICS.items():
                curr = curr_device.get(key, 0)
                base = base_device.get(key, 0)
                budget = size_budget_percent if budget_class == "size" else latency_budget_percent
                if require_device_metrics and base == 0 and curr > 0:
                    regressions.append(
                        f"{fixture_name}: {key} regressed from zero (current {curr}{unit})"
                    )
                elif isinstance(curr, (int, float)) and isinstance(base, (int, float)) and base > 0:
                    diff_pct = (curr - base) / base * 100.0
                    if diff_pct > budget:
                        regressions.append(
                            f"{fixture_name}: {key} regressed by {diff_pct:.1f}% "
                            f"(baseline {base}{unit} -> current {curr}{unit}, budget +{budget}%)"
                        )

    return regressions


def _without_duplicate_keys(pairs: list[tuple[str, object]]) -> dict[str, object]:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key {key!r}")
        result[key] = value
    return result


def load_json_object(
    path: Path, label: str, parser: argparse.ArgumentParser, *, strict: bool = False
) -> dict:
    try:
        data = json.loads(
            path.expanduser().read_text(),
            object_pairs_hook=_without_duplicate_keys if strict else None,
        )
    except (OSError, UnicodeError, ValueError) as error:
        parser.error(f"Cannot read {label} evidence: {error}")
    if not isinstance(data, dict):
        parser.error(f"{label} evidence must be a JSON object")
    return data


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("nexa", type=Path, help="path to the built Nexa CLI")
    parser.add_argument("output", type=Path, help="where to write benchmark.json")
    parser.add_argument("--runs", type=int, default=3, help="audits per app (default: 3)")
    parser.add_argument(
        "--baseline",
        type=Path,
        default=None,
        help="path to baseline benchmark.json to compare against",
    )
    parser.add_argument(
        "--budget-percent",
        type=float,
        default=5.0,
        help="latency regression budget percentage (default: 5.0)",
    )
    parser.add_argument(
        "--size-budget-percent",
        type=float,
        default=3.0,
        help="binary/source size regression budget percentage (default: 3.0)",
    )
    parser.add_argument(
        "--alert-only",
        action="store_true",
        help="warn on budget violation instead of exiting with failure",
    )
    parser.add_argument(
        "--device-metrics",
        type=Path,
        default=None,
        help="path to external JSON containing captured device metrics per fixture",
    )
    parser.add_argument(
        "--require-device-metrics",
        action="store_true",
        help="reject absent deviceMetrics during budget comparison (release mode)",
    )
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be at least 1")

    if args.require_device_metrics:
        if args.baseline is None or args.device_metrics is None:
            parser.error("--require-device-metrics requires --baseline and --device-metrics")
        if args.alert_only:
            parser.error("--alert-only cannot be combined with --require-device-metrics")
    for option, value in (
        ("--budget-percent", args.budget_percent),
        ("--size-budget-percent", args.size_budget_percent),
    ):
        if not math.isfinite(value) or value < 0:
            parser.error(f"{option} must be finite and nonnegative")

    baseline_data = None
    if args.baseline is not None:
        baseline_data = load_json_object(
            args.baseline, "baseline", parser, strict=args.require_device_metrics
        )
    metrics_data = None
    if args.device_metrics is not None:
        if args.require_device_metrics or args.device_metrics.expanduser().is_file():
            metrics_data = load_json_object(
                args.device_metrics, "device metrics", parser, strict=args.require_device_metrics
            )
    if args.require_device_metrics:
        failures: list[str] = []
        baseline_fixtures = release_fixtures(baseline_data, "baseline", failures)
        expected = set(FIXTURES)
        for fixture in sorted(expected - baseline_fixtures.keys()):
            failures.append(f"baseline: missing fixture '{fixture}'")
        for fixture in sorted(baseline_fixtures.keys() - expected):
            failures.append(f"baseline: unexpected fixture '{fixture}'")
        validate_device_evidence(baseline_fixtures, "baseline", failures)
        current_fixtures = {
            fixture: {"median": {"deviceMetrics": metrics_data.get(fixture)}}
            for fixture in FIXTURES
        }
        validate_device_evidence(current_fixtures, "current", failures)
        if failures:
            parser.error("\n".join(failures))

    nexa = args.nexa.expanduser().resolve()
    if not nexa.is_file():
        parser.error(f"Nexa CLI does not exist: {nexa}")

    args.output.mkdir(parents=True, exist_ok=True)
    fixtures: dict[str, object] = {}
    with tempfile.TemporaryDirectory(prefix="nexa-benchmark-") as temp:
        for fixture in FIXTURES:
            source = ROOT / "examples" / f"{fixture}.nx"
            samples = []
            for run in range(args.runs):
                report_path = Path(temp) / f"{fixture}-{run}.json"
                subprocess.run(
                    [str(nexa), "audit", str(source), "--target", "all", "--out", str(report_path)],
                    cwd=ROOT,
                    check=True,
                    stdout=subprocess.DEVNULL,
                )
                report = json.loads(report_path.read_text())
                performance = report["performance"]
                targets = {
                    target["target"]: {
                        "codegenMicros": target["codegenMicros"],
                        "generatedSourceBytes": target["generatedSourceBytes"],
                    }
                    for target in report["targets"]
                }
                samples.append(
                    {
                        "dependencyResolutionMicros": performance["dependencyResolutionMicros"],
                        "compilerMicros": performance["compilerMicros"],
                        "targets": targets,
                    }
                )

            target_names = samples[0]["targets"].keys()
            fixtures[fixture] = {
                "source": str(source.relative_to(ROOT)),
                "median": {
                    "dependencyResolutionMicros": median(
                        [sample["dependencyResolutionMicros"] for sample in samples]
                    ),
                    "compilerMicros": median([sample["compilerMicros"] for sample in samples]),
                    "targets": {
                        target: {
                            "codegenMicros": median(
                                [sample["targets"][target]["codegenMicros"] for sample in samples]
                            ),
                            "generatedSourceBytes": median(
                                [sample["targets"][target]["generatedSourceBytes"] for sample in samples]
                            ),
                        }
                        for target in target_names
                    },
                },
                "samples": samples,
            }

    if metrics_data is not None:
        for fixture_key, fixture_val in fixtures.items():
            if fixture_key in metrics_data:
                fixture_val["median"]["deviceMetrics"] = metrics_data[fixture_key]
            elif not args.require_device_metrics and "deviceMetrics" in metrics_data:
                fixture_val["median"]["deviceMetrics"] = metrics_data["deviceMetrics"]

    result = {
        "format": 1,
        "tool": "Nexa audit benchmark suite",
        "createdAt": datetime.now(timezone.utc).isoformat(),
        "gitRevision": git_revision(),
        "gitWorktreeDirty": git_worktree_dirty(),
        "nexaBinary": str(nexa),
        "environment": {
            "system": platform.platform(),
            "machine": platform.machine(),
            "python": platform.python_version(),
        },
        "runsPerApp": args.runs,
        "fixtures": fixtures,
    }
    destination = args.output / "benchmark.json"
    destination.write_text(json.dumps(result, indent=2) + "\n")
    print(destination)

    if baseline_data is not None:
        regressions = compare_against_baseline(
            result,
            baseline_data,
            latency_budget_percent=args.budget_percent,
            size_budget_percent=args.size_budget_percent,
            require_device_metrics=args.require_device_metrics,
        )
        if regressions:
            print(f"\n⚠️  Benchmark budget violations detected ({len(regressions)}):", file=sys.stderr)
            for regression in regressions:
                print(f"  - {regression}", file=sys.stderr)
            if not args.alert_only:
                return 1
        else:
            print("\n✅ All benchmark measurements within performance budgets.")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
