"""The stored recordings of the Nightly's tuned builds (tools/ci/recording.py): whatever is wrong with one, the build is a
normal one and never uses it."""
import contextlib
import datetime as dt
import io
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools.ci import recording

COUNTS = b"counts of the game " * 1000
MADE = dt.date(2026, 12, 28)


class RecordingTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        play = self.folder / "play.profdata"
        play.write_bytes(COUNTS)
        packed, entry = recording.pack("linux", play, "a" * 40, "1.99.1", MADE)
        self.stored = {"linux": entry}
        self.assets = {recording.RELEASE + packed.name: packed.read_bytes()}
        self.out = self.folder / "fetched.profdata"

    def fetch(self, system="linux", rust="1.99.1", today=MADE):
        def download(url):
            if url not in self.assets:
                raise OSError("404")
            return self.assets[url]
        said = io.StringIO()
        with mock.patch.object(recording, "download", download), contextlib.redirect_stdout(said):
            problem = recording.fetch(system, self.out, self.stored, rust, today)
        return problem, said.getvalue()

    def test_a_packed_recording_comes_back_as_it_was(self):
        problem, said = self.fetch()
        self.assertIsNone(problem)
        self.assertEqual(self.out.read_bytes(), COUNTS)
        self.assertNotIn("::warning::", said)

    def test_an_old_one_is_used_with_a_warning(self):
        problem, said = self.fetch(today=MADE + dt.timedelta(days=recording.OLD_DAYS + 1))
        self.assertIsNone(problem)
        self.assertTrue(self.out.exists())
        self.assertIn("::warning::", said)

    def test_a_missing_or_wrong_one_leaves_no_file(self):
        url, = self.assets
        for name, assets, how in (("none is stored", self.assets, {"system": "windows"}),
                                  ("another Rust", self.assets, {"rust": "2.0.0"}),
                                  ("no download", {}, {}),
                                  ("other content", {url: self.assets[url] + b"x"}, {})):
            with self.subTest(name):
                self.assets = assets
                problem, _ = self.fetch(**how)
                self.assertTrue(problem)
                self.assertFalse(self.out.exists())


if __name__ == "__main__":
    unittest.main()
