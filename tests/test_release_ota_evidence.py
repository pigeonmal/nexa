"""Synthetic inputs only; no physical-device measurements are produced here."""

import hashlib
import unittest

import release_ota_evidence as gate


def fixture():
    report = {
        "format": "nexa-release-ota-parity-v1",
        "commit": "a" * 40,
        "fixtureSha256": "b" * 64,
        "platforms": {},
    }
    numbers = {
        "frameP95Ms": 12, "frameP99Ms": 15, "presentedFps": 60, "jankPct": 0,
        "cpuMsPerSec": 100, "steadyRamMiB": 47, "peakRamMiB": 55, "tapToFrameMs": 13,
        "coldStartMs": 180, "activationToFrameMs": 22, "rollbackToFrameMs": 40,
    }
    for os_name in ("ios", "android"):
        device = {
            "physical": True, "release": True, "deviceModel": "fixture",
            "osVersion": "fixture", "toolchain": "fixture", "memoryMetric": "fixture",
            "workloadId": "fixture", "refreshHz": 60,
        }
        report["platforms"][os_name] = device
        for group, (metrics, modes, minimum) in gate.GROUPS.items():
            device[group] = []
            for i in range(minimum):
                samples = {}
                for mode in modes:
                    trace = hashlib.sha256(f"{os_name}:{group}:{i}:{mode}".encode()).hexdigest()
                    samples[mode] = {
                        "parity": True, "captureErrors": 0, "traceSha256": trace,
                        **{m: numbers[m] for m in metrics},
                    }
                offset = i % len(modes)
                device[group].append({"order": list(modes[offset:] + modes[:offset]), "samples": samples})
    policy = {
        "vsAot": {m: 0 for m in gate.WORKLOAD + gate.STARTUP},
        "vsOtaPortable": {m: 0 for m in gate.METRICS},
    }
    return report, policy


class EvidenceTests(unittest.TestCase):
    def test_complete_comparable_evidence(self):
        report, policy = fixture()
        summary, failures = gate.compare_report(report, policy)
        self.assertEqual(failures, [])
        self.assertEqual(summary["ios"]["workload"]["pairs"], 10)

    def test_rollback_compared_to_ota_not_aot(self):
        report, policy = fixture()
        for pair in report["platforms"]["ios"]["rollback"]:
            pair["samples"]["otaHybrid"]["rollbackToFrameMs"] = 100
        _, failures = gate.compare_report(report, policy)
        self.assertEqual(len(failures), 1)
        self.assertIn("60.000 worse than otaPortable", failures[0])
        policy["vsOtaPortable"]["rollbackToFrameMs"] = 60
        self.assertEqual(gate.compare_report(report, policy)[1], [])

    def test_worst_tail_direction_and_rank(self):
        report, policy = fixture()
        sample = report["platforms"]["ios"]["workload"][3]["samples"]["otaHybrid"]
        sample["presentedFps"] = 57
        _, failures = gate.compare_report(report, policy)
        self.assertEqual(len(failures), 2)
        self.assertTrue(all("presentedFps: 3.000 worse" in reason for reason in failures))
        self.assertEqual(gate.percentile(range(20, 0, -1), 95), 19)
        self.assertEqual(gate.percentile(range(20, 0, -1), 5), 1)

    def test_paired_degradation_is_not_difference_of_marginal_tails(self):
        report, policy = fixture()
        for i, round_data in enumerate(report["platforms"]["ios"]["startup"]):
            round_data["samples"]["otaPortable"]["coldStartMs"] = 100 if i % 2 == 0 else 200
            round_data["samples"]["otaHybrid"]["coldStartMs"] = 200 if i % 2 == 0 else 100
        summary, failures = gate.compare_report(report, policy)
        group = summary["ios"]["startup"]
        self.assertEqual(group["tail"]["otaPortable"], group["tail"]["otaHybrid"])
        self.assertEqual(group["pairedDegradationP95"]["otaPortable"]["coldStartMs"], 100)
        self.assertTrue(any("100.000 worse than otaPortable" in reason for reason in failures))

    def test_missing_paired_mode_and_nonfinite_fail_closed(self):
        for make_invalid in (
            lambda mode_data: mode_data.pop("otaHybrid"),
            lambda mode_data: mode_data["otaHybrid"].update(coldStartMs=float("nan")),
        ):
            report, policy = fixture()
            make_invalid(report["platforms"]["android"]["startup"][0]["samples"])
            with self.assertRaises(ValueError):
                gate.compare_report(report, policy)

    def test_duplicate_traces_and_unspecified_thresholds_rejected(self):
        report, policy = fixture()
        sample = report["platforms"]["android"]["startup"][0]["samples"]
        sample["otaHybrid"]["traceSha256"] = sample["otaPortable"]["traceSha256"]
        with self.assertRaisesRegex(ValueError, "duplicate capture"):
            gate.compare_report(report, policy)
        policy["vsAot"].pop("coldStartMs")
        with self.assertRaisesRegex(ValueError, "expected explicit deltas"):
            gate.compare_report(report, policy)

    def test_position_bias_and_duplicate_json_fields_rejected(self):
        report, policy = fixture()
        rounds = report["platforms"]["ios"]["workload"]
        rounds[1]["order"] = rounds[0]["order"]
        with self.assertRaisesRegex(ValueError, "balance modes"):
            gate.compare_report(report, policy)
        with self.assertRaisesRegex(ValueError, "duplicate JSON key"):
            gate.unique_object([("ios", {}), ("ios", {})])
