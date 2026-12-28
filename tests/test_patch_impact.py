"""The patch report should survive missing pins, and skip irrelevant diffs."""
from collections import Counter
import hashlib
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import zipfile

from tools.ci import patch_impact as impact


class PatchImpactTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.work = Path(directory.name)

    def test_slow_pins_cannot_spend_the_budget_of_later_stages(self):
        # The first fetch spends the remaining time. An already cached, less
        # common pin must still be compared, and a partial index must stay out.
        cache = self.work / "cache"
        (cache / "pins" / "third").mkdir(parents=True)
        (cache / "pins" / "third" / "index.json").write_text("{}")
        clock = [0]

        def slow(pin, dest, version, deadline):
            dest.mkdir()
            (dest / "index.json").write_text("partial")
            clock[0] += 500
            raise subprocess.TimeoutExpired("index", 500)

        with patch.object(impact, "fetch_pin", slow), patch.object(impact.time, "monotonic", lambda: clock[0]):
            impact.prepare_pins(Counter(first=5, second=4, third=3), self.work, "26.4.1")
        self.assertEqual(clock[0], 500)
        self.assertEqual([p.name for p in (self.work / "pins").iterdir()], ["third"])
        self.assertFalse((cache / "pins" / "first").exists())

    def test_cached_packages_are_verified_again_and_read_without_a_network(self):
        packages = self.work / "cache/packages"
        packages.mkdir(parents=True)
        archive = self.work / "mod.zip"
        pin = "a" * 40
        with zipfile.ZipFile(archive, "w") as bundle:
            bundle.writestr("horizon-mod.toml", f"[native]\ngame='26.4.1'\nhorizon='{pin}'\n[[native.mixin]]")
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        archive.rename(packages / (digest + ".hmod"))
        (packages / ("b" * 64 + ".hmod")).write_bytes((packages / (digest + ".hmod")).read_bytes())
        mods = [{"url": "https://github.com/test/mod", "sha256": sha} for sha in [digest, "b" * 64]]
        with patch.object(impact.mod_impact, "packages", return_value=mods), \
                patch("urllib.request.urlopen", side_effect=OSError):
            self.assertEqual(impact.collect(None, self.work, "26.4.1"), 1)
        self.assertEqual([p.stem for p in (self.work / "mods").iterdir()], [digest])

    def test_unchanged_indexes_skip_the_registry(self):
        with patch.object(impact, "sources"), patch.object(impact, "game", return_value="26.4.1"), \
                patch.object(impact, "index", lambda root, dest: dest.write_bytes(b"same")):
            self.assertFalse(impact.scope(self.work))


if __name__ == "__main__":
    unittest.main()
