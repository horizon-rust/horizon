"""tools/tuned_build.py: its two builds must name every function alike, and a failed play must not become a recording."""
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from tools import tuned_build


class TunedBuildTests(unittest.TestCase):
    def setUp(self):
        self.folder = Path(self.enterContext(tempfile.TemporaryDirectory()))

    def test_both_builds_differ_only_in_compiler_flags(self):
        calls = []

        def run(command, **kwargs):
            if command[0] == "cargo" and "--release" in command:
                environment = dict(kwargs["env"])
                calls.append((command, environment.pop("RUSTFLAGS"), environment.pop("CARGO_TARGET_DIR"), environment))
                programs = Path(kwargs["env"]["CARGO_TARGET_DIR"]) / "fixture-host/release"
                programs.mkdir(parents=True)
                for name in ("horizon-official", "horizon-ctl", "horizon-server"):
                    (programs / name).write_text(name)
            elif command[1:2] == ["merge"]:
                Path(command[3]).write_text("recording")
            return subprocess.CompletedProcess(command, 0, "", "")

        def play(*_):
            counts = self.folder / "counts"
            counts.mkdir()
            (counts / "game.profraw").write_text("counts")

        with patch.object(tuned_build.subprocess, "run", side_effect=run), \
             patch.object(tuned_build, "host", return_value="fixture-host"), patch.object(tuned_build.lab, "ROOT", self.folder), \
             patch.object(tuned_build, "play_server"), patch.object(tuned_build, "play_game", side_effect=play), \
             patch.dict(tuned_build.os.environ, RUSTFLAGS="-Ctarget-feature=+crt-static"):
            recording = tuned_build.record(self.folder, Path("llvm-profdata"))
            programs = tuned_build.build(self.folder, f"-Cprofile-use={recording}")
        counting, tuned = calls
        # Cargo makes a function's name from its own command and settings: one that differed would lose the counts.
        self.assertEqual(counting[0], tuned[0])
        self.assertEqual(counting[3], tuned[3])
        for _, flags, _, _ in calls:
            self.assertTrue(flags.startswith("-Ctarget-feature=+crt-static "), flags)
        self.assertNotEqual(counting[2], tuned[2])
        self.assertEqual((programs / "horizon-client").read_text(), "horizon-official")

    def test_a_server_that_failed_stops_the_recording(self):
        report = self.folder / "server.json"

        def bench(command, **_):
            report.write_text('{"runs": [{"server": "horizon", "error": "the server exited"}]}')
            return subprocess.CompletedProcess(command, 0, "", "")

        with patch.object(tuned_build.subprocess, "run", side_effect=bench), self.assertRaises(SystemExit):
            tuned_build.play_server(Path("programs"), Path("bots"), report)


if __name__ == "__main__":
    unittest.main()
