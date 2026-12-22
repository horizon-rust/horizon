import csv
import io
import unittest
from unittest.mock import patch

from tools import tnt_chain_bench as bench


class ChainTests(unittest.TestCase):
    def test_large_cube_tiles_without_overlap_or_oversized_fills(self):
        for side in (3, 10, 99, 100):
            boxes = list(bench.slabs(side))
            bottom = 200 - side // 2
            for x, y, z, right, top, back in boxes:
                self.assertEqual((x, z, right, back), (-(side // 2),) * 2 + ((side - 1) // 2,) * 2)
                self.assertEqual(y, bottom)
                self.assertLessEqual(side * side * (top - y + 1), 32768)
                bottom = top + 1
            self.assertEqual(bottom, 200 + (side + 1) // 2)

    def setUp(self):
        self.stream = io.StringIO()
        self.report = {}

    def simulate(self, samples):
        def control(line, timeout):
            if line == "status":
                seconds, frames, ticks, count = next(samples)
                clock.return_value = seconds
                return {"screen": "playing", "frames": frames, "ticks": ticks,
                        "server": {"entities": {"minecraft:tnt": count}}}

        with patch.object(bench.time, "monotonic", return_value=0) as clock, patch.object(bench.time, "sleep"):
            bench.measure(control, 10, 60, self.stream, self.report)

    def test_stall_in_first_blast_counts_and_recovery_is_separate(self):
        self.simulate(iter([(0, 0, 0, 0), (3, 900, 60, 0), (6, 1800, 120, 1),
                            (10, 1801, 125, 72), (11, 1810, 130, 0), (13, 2410, 170, 0)]))
        self.assertEqual(self.report["baseline_fps"], 300)
        self.assertEqual(self.report["chain_fps"], 2)
        self.assertEqual(self.report["min_interval_fps"], 0.25)
        self.assertEqual(self.report["peak_active"], 72)
        self.assertEqual(self.report["recovery_fps"], 300)

    def test_single_fuse_is_not_a_chain(self):
        with self.assertRaisesRegex(RuntimeError, "no secondary"):
            self.simulate(iter([(0, 0, 0, 0), (3, 600, 60, 0), (4, 800, 80, 1),
                                (7, 1400, 140, 0), (9, 1800, 180, 0)]))

    def test_timeout_preserves_measurements_without_claiming_completion(self):
        with self.assertRaises(TimeoutError):
            self.simulate(iter([(0, 0, 0, 0), (3, 600, 60, 0), (63, 650, 80, 200)]))
        rows = list(csv.DictReader(io.StringIO(self.stream.getvalue())))
        self.assertEqual(rows[-1]["active_tnt"], "200")
        self.assertNotIn("chain_fps", self.report)
