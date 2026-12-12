import io
import json
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

from tools import parity_repeatability as repeatability

CHUNK_PROMOTION = {"scenario": "chunk_promotion", "seed": 12345, "prepromoted": False}


class FirstDifferenceTests(unittest.TestCase):
    def test_identical_json_has_no_difference(self):
        value = {"a": [1, {"b": 2}], "c": None}
        self.assertIsNone(repeatability.first_difference(value, json.loads(json.dumps(value))))

    def test_first_difference_names_path_and_both_values_in_sorted_key_order(self):
        left = {"z": 1, "a": {"deep": [0, 1, 2]}}
        right = {"z": 9, "a": {"deep": [0, 5, 2]}}
        where, field, x, y = repeatability.first_difference(left, right)
        self.assertEqual((where, field, x, y), ("<document>", "a.deep[1]", 1, 5))

    def test_a_missing_key_or_length_differs_at_its_path(self):
        self.assertEqual(repeatability.first_difference({"a": 1}, {"a": 1, "b": 2})[1], "b")
        self.assertEqual(repeatability.first_difference([1, 2], [1])[:2], ("<document>", "#len"))

    def test_tick_dumps_align_by_tick_and_name_the_first_differing_tick_and_field(self):
        def dump(ages):
            return [{"tick": i, "entities": [{"type": "minecraft:item", "Age": age}]} for i, age in enumerate(ages)]
        found = repeatability.first_difference(dump([0, 0, 0, 1]), dump([0, 0, 0, 0, 1]))
        self.assertEqual((found[0], found[1]), ("tick 3", "entities[0].Age"))
        self.assertEqual(found[2:], (1, 0))
        self.assertIsNone(repeatability.first_difference(dump([0, 1]), dump([0, 1])))

    def test_text_compares_by_line(self):
        found = repeatability.first_difference("one\ntwo\nthree", "one\n2\nthree")
        self.assertEqual(found, ("line 2", "<line>", "two", "2"))


class CheckCommandTests(unittest.TestCase):
    def run_check(self, left, right, case="chunk_promotion"):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "run1.json", Path(tmp) / "run2.json"
            a.write_text(json.dumps(left))
            b.write_text(json.dumps(right))
            out = io.StringIO()
            with redirect_stdout(out):
                code = repeatability.main(["check", str(a), str(b), "--case", case])
            return code, out.getvalue()

    def test_identical_runs_pass(self):
        code, text = self.run_check({**CHUNK_PROMOTION, "first_age_step": 1}, {**CHUNK_PROMOTION, "first_age_step": 1})
        self.assertEqual(code, 0)
        self.assertIn("identical", text)

    def test_a_differing_chunk_promotion_run_is_quarantined_by_the_registry_entry(self):
        code, text = self.run_check({**CHUNK_PROMOTION, "first_age_step": 17},
                                    {**CHUNK_PROMOTION, "first_age_step": 22})
        self.assertEqual(code, 1)
        self.assertIn("first_age_step", text)
        self.assertIn("quarantined by quarantine-chunk-promotion-pacing", text)

    def test_an_unquarantined_difference_is_reported_as_a_new_case(self):
        code, text = self.run_check({"x": 1}, {"x": 2}, case="some_new_scenario")
        self.assertEqual(code, 1)
        self.assertIn("not quarantined", text)

    def test_the_registry_holds_the_chunk_promotion_quarantine_entry(self):
        verdict = repeatability.quarantine_verdict("chunk_promotion", False)
        self.assertIn("quarantined by quarantine-chunk-promotion-pacing", verdict)
        self.assertIn("stale", repeatability.quarantine_verdict("chunk_promotion", True))
        self.assertIsNone(repeatability.quarantine_verdict("some_new_scenario", False))


if __name__ == "__main__":
    unittest.main()
