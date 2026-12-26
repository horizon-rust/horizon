"""Tests for the parity-health dashboard."""
import io
import json
import contextlib
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from tools.ci.ignored_tests import Row
from tools.parity_health import (aggregate, inventory_harnesses, main,
                            normalize_marks, render)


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
    def test_counts_from_a_known_fixture(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "test_alpha_parity.py").write_text("", encoding="utf-8")
            (root / "test_beta_parity.py").write_text("", encoding="utf-8")
            (root / "gamma_corpus.py").write_text("", encoding="utf-8")
            inv = inventory_harnesses(root)
        self.assertEqual(inv["parity_count"], 2)
        self.assertEqual(inv["corpus_count"], 1)
        self.assertEqual(inv["parity_topics"], ["alpha", "beta"])
        self.assertEqual(inv["corpus_topics"], ["gamma"])

    def test_counts_real_harnesses_and_corpus_scripts(self):
        inv = inventory_harnesses()
        self.assertGreater(inv["parity_count"], 500)
        self.assertGreater(inv["corpus_count"], 50)
        # A known harness topic is present, stripped of its filename suffix.
        self.assertIn("redstone", inv["parity_topics"])


class NormalizeMarks(unittest.TestCase):
    def test_none_mark_becomes_a_string_key(self):
        self.assertEqual(normalize_marks({"daily": 3, None: 2}),
                         {"daily": 3, "known_failure": 2})

    def test_json_dumps_mixed_marks_without_error(self):
        import json as _json
        # The exact failure mode: sort_keys over mixed None/str keys.
        out = _json.dumps({"by_mark": normalize_marks({"daily": 3, None: 2})},
                          sort_keys=True)
        self.assertIn("known_failure", out)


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

    def _run_with_dir(self, argv, tools_dir):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = main(argv, tools_dir=tools_dir)
        return code, out.getvalue()

    def test_text_runs_and_exits_zero(self):
        code, out = self._run(["--top", "3", "--packages", "3"])
        self.assertEqual(code, 0)
        self.assertIn("Parity health summary", out)
        self.assertIn("Hotspots", out)

    def test_json_harness_counts_are_literal_from_a_fixture(self):
        # Independent expected values: a temp tools dir with known filenames,
        # not derived from the discovery function's own output.
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "test_one_parity.py").write_text("", encoding="utf-8")
            (root / "two_corpus.py").write_text("", encoding="utf-8")
            code, out = self._run_with_dir(["--json"], root)
        self.assertEqual(code, 0)
        data = json.loads(out)
        self.assertEqual(data["harnesses"]["parity_count"], 1)
        self.assertEqual(data["harnesses"]["corpus_count"], 1)
        # by_mark keys are strings even with mixed marks.
        self.assertTrue(all(isinstance(k, str)
                            for k in data["ignored"]["by_mark"]))

    def test_json_is_valid(self):
        code, out = self._run(["--json"])
        self.assertEqual(code, 0)
        data = json.loads(out)
        self.assertGreater(data["ignored"]["total_rows"], 0)
        self.assertIn("by_mark", data["ignored"])
        self.assertIn("hotspots", data["ignored"])


if __name__ == "__main__":
    unittest.main()
