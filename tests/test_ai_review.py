import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools.ci import ai_review as ar


class CommentTests(unittest.TestCase):
    def test_starts_with_the_agent_mark_and_owns_one_comment(self):
        text = ar.format_comment("## Review\n\nNothing to report.", model="m/x", sha="abcdef1234567890")
        self.assertTrue(text.startswith("🤖 Agent: "))
        self.assertIn(ar.MARKER, text)
        self.assertIn("Model `m/x`", text)
        self.assertIn("`abcdef123456`", text)

    def test_a_mention_in_the_review_cannot_ping_anyone(self):
        text = ar.format_comment("Thanks @octocat and @everyone.")
        self.assertNotIn("@octocat", text)
        self.assertNotIn("@everyone", text)
        self.assertIn("@\u200boctocat", text)

    def test_terminal_escapes_are_dropped(self):
        self.assertEqual(ar.clean("\x1b[1mbold\x1b[0m"), "bold")

    def test_a_preamble_above_the_review_is_dropped(self):
        text = "I'll start by reading the diff.\n## Review\n\n### Verdict\nReady."
        self.assertTrue(ar.strip_preamble(text).startswith("## Review"))
        self.assertEqual(ar.strip_preamble("No findings."), "No findings.")

    def test_a_review_over_the_limit_is_cut_with_a_note(self):
        text = ar.format_comment("line\n" * ar.MAX_COMMENT)
        self.assertLessEqual(len(text.encode()), ar.MAX_COMMENT)
        self.assertTrue(text.endswith(ar.TRUNCATED))

    def test_the_missing_review_says_why_and_offers_a_retry(self):
        text = ar.format_comment(ar.unavailable("failure", "https://example.invalid/run"))
        self.assertIn("did not run", text)
        self.assertIn("failure", text)
        self.assertIn("/review", text)
        self.assertIn("https://example.invalid/run", text)


class CollectTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        patcher = mock.patch.object(ar, "ROOT", Path(self.tmp.name) / ".ai-review")
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_writes_the_api_data_and_caps_the_diff(self):
        meta = {"number": 7, "title": "t", "changedFiles": 1}
        patch = b"x" * (ar.MAX_DIFF + 1000)
        with mock.patch.object(ar, "gh", side_effect=[json.dumps(meta).encode(), patch]), \
                mock.patch.dict(os.environ, {"REPO": "o/r", "PR": "7"}):
            ar.collect()
        self.assertEqual(json.loads((ar.ROOT / "pr.json").read_text())["number"], 7)
        diff = (ar.ROOT / "diff.patch").read_bytes()
        self.assertTrue(diff.startswith(patch[:ar.MAX_DIFF]))
        self.assertIn(b"truncated here", diff[-200:])


class PostTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        patcher = mock.patch.object(ar, "ROOT", Path(self.tmp.name) / ".ai-review")
        patcher.start()
        self.addCleanup(patcher.stop)
        ar.ROOT.mkdir(parents=True)
        (ar.ROOT / "review.md").write_text("## Review\n\n### Verdict\nReady.")
        (ar.ROOT / "pr.json").write_text(json.dumps({"headRefOid": "0123456789abcdef"}))

    def test_edits_its_own_last_comment_and_reads_the_head_from_the_api(self):
        seen = {}

        def fake_gh(*args):
            seen["args"] = args
            seen["body"] = Path(args[args.index("--body-file") + 1]).read_text(encoding="utf-8")
            return b""

        with mock.patch.object(ar, "gh", side_effect=fake_gh), \
                mock.patch.dict(os.environ, {"REPO": "o/r", "PR": "7", "MODEL": "m/x",
                                             "REVIEW_STATUS": "success", "RUN_URL": ""}):
            ar.post()
        self.assertIn("--edit-last", seen["args"])
        self.assertIn("--create-if-none", seen["args"])
        self.assertTrue(seen["body"].startswith("🤖 Agent: "))
        self.assertIn("`0123456789ab`", seen["body"])
        self.assertIn("Ready.", seen["body"])

    def test_an_empty_review_is_reported_as_not_run(self):
        (ar.ROOT / "review.md").write_text("  \n")
        seen = {}

        def fake_gh(*args):
            seen["body"] = Path(args[args.index("--body-file") + 1]).read_text(encoding="utf-8")
            return b""

        with mock.patch.object(ar, "gh", side_effect=fake_gh), \
                mock.patch.dict(os.environ, {"REPO": "o/r", "PR": "7", "REVIEW_STATUS": "failure",
                                             "RUN_URL": "u"}):
            ar.post()
        self.assertIn("did not run", seen["body"])
        self.assertIn("failure", seen["body"])

    def test_a_failed_review_quotes_the_cli_error(self):
        (ar.ROOT / "review.md").unlink()
        (ar.ROOT / "opencode.log").write_text(
            "\x1b[0m\n> ai-review · deepseek-v4.1-flash-free\n"
            "\x1b[91m\x1b[1mError: \x1b[0mFree usage limit reached, connect a provider.\n")
        seen = {}

        def fake_gh(*args):
            seen["body"] = Path(args[args.index("--body-file") + 1]).read_text(encoding="utf-8")
            return b""

        with mock.patch.object(ar, "gh", side_effect=fake_gh), \
                mock.patch.dict(os.environ, {"REPO": "o/r", "PR": "7", "REVIEW_STATUS": "failure",
                                             "RUN_URL": ""}):
            ar.post()
        self.assertIn("Free usage limit reached, connect a provider.", seen["body"])
        self.assertNotIn("\x1b", seen["body"])
        self.assertIn("`failure`", seen["body"])


if __name__ == "__main__":
    unittest.main()
