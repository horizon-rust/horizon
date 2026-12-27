"""tools/tuned_build.py: its two builds must name every function alike, and an incomplete play must not become a recording."""
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from tools import tuned_build


class TunedBuildTests(unittest.TestCase):
    def setUp(self):
        # Its space must reach the compiler inside one flag.
        self.folder = Path(self.enterContext(tempfile.TemporaryDirectory(prefix="tuned build ")))

    def test_both_builds_differ_only_in_compiler_flags(self):
        calls = []
        tuned = self.folder / "tuned"

        def run(command, **kwargs):
            if command[0] == "cargo" and "--release" in command:
                environment = dict(kwargs["env"])
                flags = environment.pop("CARGO_ENCODED_RUSTFLAGS").split("\x1f")
                target = Path(environment.pop("CARGO_TARGET_DIR"))
                calls.append((command, environment, flags, target))
                programs = target / "fixture-host/release"
                programs.mkdir(parents=True)
                for name in ("horizon-official", "horizon-ctl", "horizon-server"):
                    (programs / name).write_text(name)
            elif command[1:2] == ["merge"]:
                Path(command[3]).write_text("recording")
            return subprocess.CompletedProcess(command, 0, "", "")

        def play(*_):
            (tuned / "counts").mkdir()
            (tuned / "counts/game.profraw").write_text("counts")

        with patch.object(tuned_build.subprocess, "run", side_effect=run), \
             patch.object(tuned_build, "host", return_value="fixture-host"), \
             patch.object(tuned_build, "profdata", return_value=Path("llvm-profdata")), \
             patch.object(tuned_build.lab, "ROOT", self.folder), patch.object(tuned_build.lab, "RESOURCES", self.folder), \
             patch.object(tuned_build.lab, "cargo_target", return_value=self.folder), \
             patch.object(tuned_build, "play_server"), patch.object(tuned_build, "play_game", side_effect=play), \
             patch.object(tuned_build.sys, "argv", ["tuned_build.py"]), patch.object(tuned_build.sys, "platform", "linux"), \
             patch.dict(tuned_build.os.environ, RUSTFLAGS="-Ctarget-feature=+crt-static"):
            tuned_build.os.environ.pop("CARGO_ENCODED_RUSTFLAGS", None)
            tuned_build.main()
        counting, final = calls
        # Cargo makes a function's name from its own command and settings: one that differed would lose the counts.
        self.assertEqual(counting[:2], final[:2])
        own = "-Ctarget-feature=+crt-static"
        self.assertEqual(counting[2], [own, f"-Cprofile-generate={tuned / 'counts'}", *tuned_build.COUNTING])
        self.assertEqual(final[2], [own, f"-Cprofile-use={tuned / 'play.profdata'}"])
        self.assertNotEqual(counting[3], final[3])
        self.assertEqual((tuned / "fixture-host/release/horizon-client").read_text(), "horizon-official")

    def test_only_a_complete_server_run_is_a_recording(self):
        report = self.folder / "server.json"
        complete = {"behaviour": "walk", "bots": 10, "bots_joined": 10, "bots_failed": []}

        def play(run):
            report.write_text(json.dumps({"runs": [complete, {**complete, **run}]}))
            with patch.object(tuned_build.subprocess, "run"):
                tuned_build.play_server(Path("programs"), Path("bots"), report)

        play({})
        for wrong in ({"error": "the server exited"}, {"problems": {"panicked": 1}}, {"killed": True},
                      {"bots_joined": None}, {"bots_failed": [{"error": "kicked"}]}):
            with self.subTest(wrong), self.assertRaises(SystemExit):
                play(wrong)


if __name__ == "__main__":
    unittest.main()
