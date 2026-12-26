"""Tests for the parity-health dashboard."""
import io
import json
import contextlib
import unittest
from pathlib import Path

from tools.ci.ignored_tests import Row
from tools.parity_health import aggregate, inventory_harnesses, main, render


def _row(package, test, reference, mark=None, file="ignored-tests/x.txt",
         reason=None):
    return Row(package, test, reference, mark, file, reason)


class Aggregate(unittest.TestCase):
    def _rows(self):
        return [
            _row("horizon-client", "a", "lib", "daily",
                 "ignored-tests/daily-horizon-client.txt", "slow"),
            _row("horizon-client", "b", "lib", "daily",
                 "ignored-tests/daily-horizon-client.txt", "slow"),
            _row("horizon-world", "c", "issue-1", None,
                 "ignored-tests/issue-1.txt"),
            _row("horizon-client", "d", "lib", "manual",
                 "ignored-tests/manual-x.txt"),
        ]

    def test_counts_rows_files_marks_packages_and_hotspots(self):
        agg = aggregate(self._rows())
        self.assertEqual(agg["total_rows"], 4)
        self.assertEqual(agg["total_files"], 3)
        self.assertEqual(agg["by_mark"]["daily"], 2)
        self.assertEqual(agg["by_mark"]["manual"], 1)
        self.assertEqual(agg["by_mark"][None], 1)
        self.assertEqual(agg["by_package"]["horizon-client"], 3)
        self.assertEqual(agg["by_package"]["horizon-world"], 1)
        # Hotspots are topic (file stem), biggest first.
        self.assertEqual(agg["hotspots"][0], ("daily-horizon-client", 2))


class Inventory(unittest.TestCase):
    def test_counts_real_harnesses_and_corpus_scripts(self):
        inv = inventory_harnesses()
        self.assertGreater(inv["parity_count"], 500)
        self.assertGreater(inv["corpus_count"], 50)
        # A known harness topic is present, stripped of its filename suffix.
        self.assertIn("redstone", inv["parity_topics"])


class Render(unittest.TestCase):
    def test_render_contains_the_key_sections(self):
        inv = {"parity_count": 750, "corpus_count": 118}
        agg = {
            "total_rows": 7918, "total_files": 1283,
            "by_mark": {"daily": 7730, "manual": 119, None: 5},
            "by_package": {"horizon-client": 5915, "horizon-world": 310},
            "hotspots": [("daily-horizon-client-issue-4451", 2774),
                         ("daily-horizon-client-lib", 505)],
        }
        text = render(inv, agg, top=10, packages=10)
        self.assertIn("Parity health summary", text)
        self.assertIn("750 parity", text)
        self.assertIn("7918 rows across 1283 files", text)
        self.assertIn("Ignored rows by mark:", text)
        self.assertIn("Ignored rows by package", text)
        self.assertIn("Hotspots", text)
        self.assertIn("daily-horizon-client-issue-4451", text)


class Main(unittest.TestCase):
    def _run(self, argv):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = main(argv)
        return code, out.getvalue()

    def test_text_runs_and_exits_zero(self):
        code, out = self._run(["--top", "3", "--packages", "3"])
        self.assertEqual(code, 0)
        self.assertIn("Parity health summary", out)
        self.assertIn("Hotspots", out)

    def test_json_is_valid(self):
        code, out = self._run(["--json"])
        self.assertEqual(code, 0)
        data = json.loads(out)
        self.assertEqual(data["harnesses"]["parity_count"],
                         inventory_harnesses()["parity_count"])
        self.assertGreater(data["ignored"]["total_rows"], 0)
        self.assertIn("by_mark", data["ignored"])
        self.assertIn("hotspots", data["ignored"])


if __name__ == "__main__":
    unittest.main()
