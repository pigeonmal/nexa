import sqlite3
import unittest

from android_release_sample import query_workload, summarize


NS = 1_000_000


class AndroidTraceSampleTests(unittest.TestCase):
    def fixture(self):
        sidecar = {
            "parityPassed": True, "workloadStartNs": 0, "workloadEndNs": 2000 * NS,
            "steadyStartNs": 1000 * NS, "steadyEndNs": 1900 * NS,
            "taps": [{"inputNs": NS, "surfaceFrameToken": 1}],
        }
        frames = [
            {"token": i + 1, "display": i + 100, "ts": i * 20 * NS, "duration": 8 * NS,
             "jank": "None", "present": "On-time Present"}
            for i in range(50)
        ]
        display = {row["display"]: row["ts"] + 12 * NS for row in frames}
        memory = [{"ts": i * 100 * NS, "bytes": (50 if i < 10 else 40) * 1048576}
                  for i in range(20)]
        return sidecar, frames, 200 * NS, memory, "a" * 64, display

    def trace(self):
        db = sqlite3.connect(":memory:")
        self.addCleanup(db.close)
        db.row_factory = sqlite3.Row
        db.executescript("""
            CREATE TABLE trace_bounds(start_ts,end_ts);
            INSERT INTO trace_bounds VALUES(0,2000000000);
            CREATE TABLE stats(severity,name,value);
            CREATE TABLE process(upid INTEGER PRIMARY KEY,name);
            INSERT INTO process VALUES(1,'dev.nexa.sample'),(2,'/system/bin/surfaceflinger'),(3,'other-app');
            CREATE TABLE actual_frame_timeline_slice(
                upid,layer_name,ts,dur,surface_frame_token,display_frame_token,jank_type,present_type
            );
            CREATE TABLE thread(utid INTEGER PRIMARY KEY,upid);
            INSERT INTO thread VALUES (11,1),(22,2);
            CREATE TABLE sched(utid,ts,dur);
            INSERT INTO sched VALUES (11,-10000000,210000000),(22,0,500000000);
            CREATE TABLE process_counter_track(id,upid,name);
            INSERT INTO process_counter_track VALUES (9,1,'mem.rss'),(19,1,'mem.rss.file');
            CREATE TABLE counter(ts,value,track_id);
        """)
        sidecar, frames, _, memory, _, display = self.fixture()
        layer = "activity's surface"
        for i, row in enumerate(frames):
            db.execute("INSERT INTO actual_frame_timeline_slice VALUES (?,?,?,?,?,?,?,?)", (
                1, layer, row["ts"], row["duration"], row["token"],
                row["display"], row["jank"], row["present"],
            ))
            db.execute("INSERT INTO actual_frame_timeline_slice VALUES (?,?,?,?,?,?,?,?)", (
                2, None, display[row["display"]] - 3 * NS, 3 * NS, 0 if i % 2 else None,
                row["display"], "None", "On-time Present",
            ))
            # A different app layer/process posts even earlier; never select it.
            db.execute("INSERT INTO actual_frame_timeline_slice VALUES (?,?,?,?,?,?,?,?)", (
                3, layer, row["ts"], 2 * NS, row["token"], row["display"], "None", "On-time Present",
            ))
        db.executemany("INSERT INTO counter VALUES (?,?,9)", [(r["ts"], r["bytes"]) for r in memory])
        return db, sidecar, layer

    def test_extracts_rendered_frame_latency_not_app_posting(self):
        sample = summarize(*self.fixture())
        self.assertEqual(sample["frameP95Ms"], 12)
        self.assertEqual(sample["frameP99Ms"], 12)
        self.assertEqual(sample["tapToFrameMs"], 11)
        self.assertEqual(sample["presentedFps"], 25)
        self.assertEqual(sample["cpuMsPerSec"], 100)
        self.assertEqual(sample["steadyRamMiB"], 40)
        self.assertEqual(sample["peakRamMiB"], 50)
        self.assertEqual(sample["jankPct"], 0)

    def test_dropped_frame_contributes_to_jank_not_fps(self):
        case = self.fixture()
        case[1][-1]["present"] = "Dropped Frame"
        sample = summarize(*case)
        self.assertEqual(sample["jankPct"], 2)
        self.assertEqual(sample["presentedFps"], 24.5)

    def test_missing_display_correlation_and_duplicate_tap_rejected(self):
        case = self.fixture()
        del case[-1][100]
        with self.assertRaisesRegex(ValueError, "SurfaceFlinger"):
            summarize(*case)
        case = self.fixture()
        case[0]["taps"].append(dict(case[0]["taps"][0]))
        with self.assertRaisesRegex(ValueError, "unique"):
            summarize(*case)

    def test_non_independent_presentations_do_not_meet_minimum(self):
        case = self.fixture()
        for row in case[1]:
            row["display"] = 149
        with self.assertRaisesRegex(ValueError, "distinct"):
            summarize(*case)

    def test_does_not_infer_failed_parity_or_missing_cpu(self):
        case = self.fixture()
        case[0]["parityPassed"] = False
        with self.assertRaisesRegex(ValueError, "parity"):
            summarize(*case)
        case = list(self.fixture())
        case[2] = None
        with self.assertRaisesRegex(ValueError, "CPU"):
            summarize(*case)

    def test_sql_joins_exact_surface_to_surfaceflinger_and_clips_cpu(self):
        db, sidecar, layer = self.trace()
        query = lambda sql: [dict(row) for row in db.execute(sql)]
        frames, cpu, memory, display = query_workload(query, sidecar, "dev.nexa.sample", layer)
        self.assertEqual(len(frames), 50)
        self.assertEqual(cpu, 200 * NS)
        self.assertEqual(display[100], 12 * NS)
        self.assertEqual(summarize(sidecar, frames, cpu, memory, "a" * 64, display)["tapToFrameMs"], 11)

    def test_sql_rejects_duplicate_or_dropped_surfaceflinger_frames(self):
        db, sidecar, layer = self.trace()
        query = lambda sql: [dict(row) for row in db.execute(sql)]
        db.execute("UPDATE actual_frame_timeline_slice SET present_type='Dropped Frame' WHERE upid=2 AND display_frame_token=100")
        with self.assertRaisesRegex(ValueError, "SurfaceFlinger"):
            query_workload(query, sidecar, "dev.nexa.sample", layer)
        db.execute("UPDATE actual_frame_timeline_slice SET present_type='On-time Present' WHERE upid=2 AND display_frame_token=100")
        db.execute("INSERT INTO actual_frame_timeline_slice SELECT * FROM actual_frame_timeline_slice WHERE upid=2 AND display_frame_token=100")
        with self.assertRaisesRegex(ValueError, "SurfaceFlinger"):
            query_workload(query, sidecar, "dev.nexa.sample", layer)

    def test_sql_rejects_trace_data_loss(self):
        db, sidecar, layer = self.trace()
        db.execute("INSERT INTO stats VALUES ('data_loss','lost_packets',1)")
        with self.assertRaisesRegex(ValueError, "data loss"):
            query_workload(lambda sql: [dict(row) for row in db.execute(sql)], sidecar, "dev.nexa.sample", layer)
