"""//! Exercise the benchmark collector and its scanout log parser."""

import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest


BENCH = Path(__file__).resolve().parent
ANALYZER = runpy.run_path(str(BENCH / "analyze-bench.py"))
COUNTERS = ANALYZER["SCANOUT_COUNTERS"]
parse = ANALYZER["parse_coquille_events"]


def snapshot(event, output="DP-1", window=1, **overrides):
    counts = dict.fromkeys(COUNTERS, 0)
    counts.update(overrides)
    fields = " ".join(f"{key}={value}" for key, value in counts.items())
    return (
        "2026-12-27T18:00:00Z INFO coquille::backend::udev::scanout: scanout counters v1 "
        f'output="{output}" window={window} event="{event}" {fields}\n'
    )


class ScanoutLogTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.work = Path(work.name)
        self.log = self.work / "coquille-game-events.log"

    def test_missing_empty_legacy_and_lone_snapshot_are_unmeasured(self):
        self.assertIsNone(parse(self.log).scanout)
        self.log.write_text("")
        self.assertIsNone(parse(self.log).vrr_switches)
        self.log.write_text(
            "direct scanout: the buffer of the game is shown as it is\n"
            "direct scanout not possible for this frame: composited\n"
            "variable refresh rate switched crtc=crtc::Handle(42) on=true\n"
            + snapshot("sample", attempts=10, presented_direct=4)
        )
        events = parse(self.log)
        self.assertIsNone(events.scanout)
        self.assertEqual(events.vrr_switches, 1)

    def test_full_period_counts_each_result_and_keeps_real_zero(self):
        counters = {
            "attempts": 9,
            "eligible": 7,
            "normal_composition": 2,
            "refused": 3,
            "plane_render_failed": 2,
            "unchanged": 1,
            "render_failed": 1,
            "submit_failed": 2,
            "submitted_direct": 1,
            "submitted_composited": 4,
            "presented_direct": 0,
            "presented_composited": 4,
            "abandoned": 1,
            "scene_us": 600,
            "render_us": 8000,
            "queue_to_flip_us": 40000,
        }
        self.log.write_text(
            snapshot("begin")
            + snapshot("sample", attempts=5, submitted_direct=1, presented_composited=1)
            + 'INFO scanout presentation changed output="DP-1" path=Direct\n'
            + snapshot("end", **counters)
        )
        events = parse(self.log)
        self.assertEqual(events.scanout, {"DP-1": counters})
        self.assertEqual(events.vrr_switches, 0)

    def test_partial_periods_outputs_and_counter_resets(self):
        self.log.write_text(
            snapshot("sample", attempts=12, presented_direct=5)
            + snapshot("begin", output="HDMI-A-1", window=7)
            + snapshot("sample", attempts=20, presented_direct=8)
            + snapshot("end", output="HDMI-A-1", window=7, attempts=8, presented_composited=8)
            + 'INFO scanout counters v1 output="DP-1" window=1 event="sample" attempts=99\n'
            + snapshot("sample", attempts=1)
            + snapshot("end", attempts=3, presented_direct=1)
            + snapshot("begin", window=2)
            + snapshot("end", window=2, attempts=5, presented_direct=5)
            + snapshot("end", window=3, attempts=4, presented_direct=4)
        )
        events = parse(self.log)
        self.assertEqual(events.scanout["DP-1"]["attempts"], 15)
        self.assertEqual(events.scanout["DP-1"]["presented_direct"], 9)
        self.assertEqual(events.scanout["HDMI-A-1"]["presented_composited"], 8)
        self.assertEqual(events.scanout["HDMI-A-1"]["presented_direct"], 0)

    def test_multiple_mangohud_files_share_one_measurement(self):
        self.log.write_text(snapshot("begin") + snapshot("end", attempts=2, presented_direct=2))
        for name in ("first.csv", "second.csv"):
            (self.work / name).write_text("fps,frametime\n" + "60,16.7\n" * 10)
        runs, _, captures = ANALYZER["aggregate_runs"]("Coquille", self.work)
        self.assertEqual(len(runs), 2)
        self.assertEqual(len(captures), 1)
        events = ANALYZER["summarize_coquille_events"](captures)
        self.assertEqual(events.scanout["DP-1"]["presented_direct"], 2)

    def test_wrapper_collects_only_events_during_the_command(self):
        events = parse(self.collect(restart=False))
        self.assertEqual(events.scanout["DP-1"]["presented_direct"], 1)
        self.assertEqual(events.vrr_switches, 1)

    def test_wrapper_discards_a_truncated_session_log(self):
        self.assertIsNone(self.collect(restart=True))

    def collect(self, *, restart):
        for name in ("launch-anno117.sh", "mangohud-anno117.conf"):
            shutil.copy2(BENCH / name, self.work)
        monitor = self.work / "monitor-session.sh"
        monitor.write_text("#!/bin/sh\nexit 0\n")
        monitor.chmod(0o755)
        log = self.work / "coquille/session.log"
        log.parent.mkdir()
        log.write_text("startup\n" + snapshot("sample", attempts=99))
        new_lines = self.work / "new-events"
        new_lines.write_text(
            snapshot("begin")
            + "unrelated frame log\n"
            + "variable refresh rate switched crtc=crtc::Handle(42) on=true\n"
            + snapshot("end", attempts=1, submitted_direct=1, presented_direct=1)
        )
        results = self.work / "results"
        env = os.environ | {
            "XDG_STATE_HOME": str(self.work),
            "BENCH_ROOT": str(results),
            "BENCH_LABEL": "test",
        }
        command = 'cat "$1" > "$2"' if restart else 'cat "$1" >> "$2"'
        subprocess.run(
            [self.work / "launch-anno117.sh", "sh", "-c", command, "sh", new_lines, log],
            env=env,
            check=True,
        )
        captured = next(results.rglob("coquille-game-events.log"), None)
        if captured is None:
            return None
        self.assertNotIn("attempts=99", captured.read_text())
        self.assertNotIn("unrelated", captured.read_text())
        return captured


if __name__ == "__main__":
    unittest.main()
