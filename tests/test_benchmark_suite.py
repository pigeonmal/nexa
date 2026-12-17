"""Unit tests for the Nexa performance benchmark suite and budget comparator."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("benchmark-suite.py")
SPEC = importlib.util.spec_from_file_location("benchmark_suite", SCRIPT)
if SPEC is None or SPEC.loader is None:
    raise RuntimeError(f"could not load {SCRIPT}")
BENCHMARK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BENCHMARK)


class BenchmarkSuiteTests(unittest.TestCase):
    def make_sample_data(
        self,
        compiler_micros: int = 1000,
        codegen_micros: int = 500,
        source_bytes: int = 2000,
    ) -> dict[str, object]:
        return {
            "fixtures": {
                "counter": {
                    "median": {
                        "dependencyResolutionMicros": 100,
                        "compilerMicros": compiler_micros,
                        "targets": {
                            "swift": {
                                "codegenMicros": codegen_micros,
                                "generatedSourceBytes": source_bytes,
                            },
                            "kotlin": {
                                "codegenMicros": codegen_micros,
                                "generatedSourceBytes": source_bytes,
                            },
                        },
                    }
                }
            }
        }

    def test_median_calculation(self) -> None:
        self.assertEqual(BENCHMARK.median([10, 20, 30]), 20)
        self.assertEqual(BENCHMARK.median([10, 20, 30, 40]), 25)

    def test_compare_against_baseline_passes_within_budget(self) -> None:
        baseline = self.make_sample_data(1000, 500, 2000)
        current = self.make_sample_data(1020, 510, 2010)  # +2% compiler, +2% codegen, +0.5% bytes

        regressions = BENCHMARK.compare_against_baseline(
            current, baseline, latency_budget_percent=5.0, size_budget_percent=3.0
        )
        self.assertEqual(regressions, [])

    def test_compare_against_baseline_detects_compiler_latency_regression(self) -> None:
        baseline = self.make_sample_data(1000, 500, 2000)
        current = self.make_sample_data(1100, 500, 2000)  # +10% compiler

        regressions = BENCHMARK.compare_against_baseline(
            current, baseline, latency_budget_percent=5.0, size_budget_percent=3.0
        )
        self.assertEqual(len(regressions), 1)
        self.assertIn("compilerMicros regressed by 10.0%", regressions[0])

    def test_compare_against_baseline_detects_codegen_latency_regression(self) -> None:
        baseline = self.make_sample_data(1000, 500, 2000)
        current = self.make_sample_data(1000, 600, 2000)  # +20% codegen

        regressions = BENCHMARK.compare_against_baseline(
            current, baseline, latency_budget_percent=5.0, size_budget_percent=3.0
        )
        self.assertEqual(len(regressions), 2)  # swift and kotlin targets
        self.assertIn("codegenMicros regressed by 20.0%", regressions[0])

    def test_compare_against_baseline_detects_source_size_regression(self) -> None:
        baseline = self.make_sample_data(1000, 500, 2000)
        current = self.make_sample_data(1000, 500, 2100)  # +5% bytes (> 3% budget)

        regressions = BENCHMARK.compare_against_baseline(
            current, baseline, latency_budget_percent=5.0, size_budget_percent=3.0
        )
        self.assertEqual(len(regressions), 2)  # swift and kotlin targets
        self.assertIn("generatedSourceBytes regressed by 5.0%", regressions[0])

    def test_compare_against_baseline_detects_runtime_device_metrics_regressions(self) -> None:
        baseline = self.make_sample_data(1000, 500, 2000)
        baseline["fixtures"]["counter"]["median"]["deviceMetrics"] = {
            "tapToFrameLatencyP95Ms": 16.0,
            "jankyFramePercent": 0.5,
            "gcPauseMs": 2.0,
            "steadyMemoryMb": 45.0,
            "binarySizeKb": 8500.0,
        }
        current = self.make_sample_data(1000, 500, 2000)
        current["fixtures"]["counter"]["median"]["deviceMetrics"] = {
            "tapToFrameLatencyP95Ms": 22.0,  # +37.5% latency regression
            "jankyFramePercent": 0.5,
            "gcPauseMs": 2.0,
            "steadyMemoryMb": 55.0,  # +22.2% memory regression
            "binarySizeKb": 8500.0,
        }

        regressions = BENCHMARK.compare_against_baseline(
            current, baseline, latency_budget_percent=5.0, size_budget_percent=3.0
        )
        self.assertEqual(len(regressions), 2)
        self.assertIn("tapToFrameLatencyP95Ms regressed by 37.5%", regressions[0])
        self.assertIn("steadyMemoryMb regressed by 22.2%", regressions[1])

    def test_compare_against_baseline_rejects_missing_device_metrics_when_required(self) -> None:
        baseline = self.make_sample_data(1000, 500, 2000)
        current = self.make_sample_data(1000, 500, 2000)  # No deviceMetrics

        regressions = BENCHMARK.compare_against_baseline(
            current, baseline, latency_budget_percent=5.0, size_budget_percent=3.0, require_device_metrics=True
        )
        self.assertEqual(len(regressions), 2)
        for label in ("current", "baseline"):
            self.assertTrue(any(f"{label} counter: missing deviceMetrics" in msg for msg in regressions))

    def make_release_report(self) -> dict[str, object]:
        report = self.make_sample_data()
        report["fixtures"]["counter"]["median"]["deviceMetrics"] = {
            "tapToFrameLatencyP95Ms": 16,
            "jankyFramePercent": 0,
            "gcPauseMs": 0,
            "steadyMemoryMb": 45,
            "binarySizeKb": 8500,
        }
        return report

    def test_release_requires_comparable_fixture_names_on_both_sides(self) -> None:
        baseline = self.make_release_report()
        current = self.make_release_report()
        current["fixtures"]["showcase"] = current["fixtures"].pop("counter")
        self.assertEqual(
            BENCHMARK.compare_against_baseline(current, baseline, require_device_metrics=True),
            ["current: missing fixture 'counter'", "baseline: missing fixture 'showcase'"],
        )
        self.assertEqual(BENCHMARK.compare_against_baseline(current, baseline), [])

    def test_release_rejects_invalid_metrics_on_both_sides(self) -> None:
        for field, value in (
            ("tapToFrameLatencyP95Ms", float("nan")),
            ("tapToFrameLatencyP95Ms", 0),
            ("binarySizeKb", float("inf")),
            ("steadyMemoryMb", True),
            ("gcPauseMs", -1),
            ("jankyFramePercent", 101),
        ):
            for invalid in ("baseline", "current"):
                with self.subTest(field=field, value=value, invalid=invalid):
                    reports = {label: self.make_release_report() for label in ("baseline", "current")}
                    reports[invalid]["fixtures"]["counter"]["median"]["deviceMetrics"][field] = value
                    self.assertEqual(
                        BENCHMARK.compare_against_baseline(**reports, require_device_metrics=True),
                        [f"{invalid} counter: invalid required device metric '{field}'"],
                    )

    def test_release_detects_regression_from_zero(self) -> None:
        baseline = self.make_release_report()
        current = self.make_release_report()
        self.assertEqual(
            BENCHMARK.compare_against_baseline(current, baseline, require_device_metrics=True),
            [],
        )
        current["fixtures"]["counter"]["median"]["deviceMetrics"]["gcPauseMs"] = 1
        self.assertEqual(
            BENCHMARK.compare_against_baseline(current, baseline, require_device_metrics=True),
            ["counter: gcPauseMs regressed from zero (current 1ms)"],
        )

    def test_cli_rejects_invalid_release_arguments_before_running_audits(self) -> None:
        with tempfile.TemporaryDirectory() as temp_dir:
            temp = Path(temp_dir)
            file = temp / "input.json"
            file.write_text("[]")
            command = [sys.executable, str(SCRIPT), str(temp / "not-a-cli"), str(temp / "out")]
            strict = ["--require-device-metrics", "--baseline", str(file), "--device-metrics", str(file)]
            for args, message in (
                (["--require-device-metrics"], "requires --baseline and --device-metrics"),
                (strict + ["--alert-only"], "cannot be combined"),
                (strict, "baseline evidence must be a JSON object"),
                (["--budget-percent", "nan"], "must be finite and nonnegative"),
            ):
                with self.subTest(args=args):
                    result = subprocess.run(command + args, check=False, capture_output=True, text=True)
                    self.assertEqual(result.returncode, 2)
                    self.assertIn(message, result.stderr)
            baseline = self.make_release_report()["fixtures"]["counter"]
            file.write_text(json.dumps({"fixtures": {fixture: baseline for fixture in BENCHMARK.FIXTURES}}))
            generic_metrics = temp / "generic.json"
            generic_metrics.write_text(json.dumps({"deviceMetrics": baseline["median"]["deviceMetrics"]}))
            result = subprocess.run(
                command + strict[:-1] + [str(generic_metrics)], check=False, capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("current counter: missing deviceMetrics", result.stderr)
            self.assertFalse((temp / "out").exists())


    def test_cli_writes_format_one_in_relaxed_and_strict_modes(self) -> None:
        with tempfile.TemporaryDirectory() as temp_dir:
            temp = Path(temp_dir)
            cli = temp / "nexa"
            cli.write_text(f"#!{sys.executable}\n" + """import json, pathlib, sys
dest = pathlib.Path(sys.argv[sys.argv.index('--out') + 1])
dest.write_text(json.dumps({
    'performance': {'dependencyResolutionMicros': 1, 'compilerMicros': 1000},
    'targets': [
        {'target': target, 'codegenMicros': 500, 'generatedSourceBytes': 2000}
        for target in ('swift', 'kotlin')
    ],
}))
""")
            cli.chmod(0o700)
            fixture = self.make_release_report()["fixtures"]["counter"]
            baseline = temp / "baseline.json"
            baseline.write_text(json.dumps({"fixtures": {name: fixture for name in BENCHMARK.FIXTURES}}))
            device_metrics = temp / "device.json"
            for strict in (False, True):
                with self.subTest(strict=strict):
                    metrics = fixture["median"]["deviceMetrics"]
                    device_metrics.write_text(json.dumps(
                        {name: metrics for name in BENCHMARK.FIXTURES}
                        if strict else {"deviceMetrics": metrics}
                    ))
                    output = temp / str(strict)
                    result = subprocess.run(
                        [sys.executable, str(SCRIPT), str(cli), str(output), "--runs", "1",
                         "--baseline", str(baseline), "--device-metrics", str(device_metrics)]
                        + (["--require-device-metrics"] if strict else []),
                        check=False, capture_output=True, text=True,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    report = json.loads((output / "benchmark.json").read_text())
                    self.assertEqual(report["format"], 1)
                    self.assertEqual(set(report["fixtures"]), set(BENCHMARK.FIXTURES))
                    for value in report["fixtures"].values():
                        self.assertEqual(value["median"]["deviceMetrics"], metrics)


if __name__ == "__main__":
    unittest.main()
