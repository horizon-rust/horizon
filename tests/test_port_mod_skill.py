"""The scripts of the port-mod-to-horizon skill: what a port may claim, and what a jar says of itself."""

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import zipfile

SCRIPTS = Path(__file__).resolve().parents[1] / ".claude/skills/port-mod-to-horizon/scripts"


def load(name):
    spec = importlib.util.spec_from_file_location(name, SCRIPTS / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


check_port, inventory = load("check_port"), load("inventory")
MANIFEST = 'ported_from = { id = "a", version = "1", license = "MIT", url = "https://example.com" }\n'
TABLE = "## Behaviour\n\n| ID | Behaviour | Evidence | Horizon home | Proof | Status |\n|---|---|---|---|---|---|\n"


class CheckPort(unittest.TestCase):
    def run_on(self, row, *args, files=()):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "horizon-mod.toml").write_text(MANIFEST, encoding="utf-8")
            (root / "PORT.md").write_text(TABLE + row + "\n", encoding="utf-8")
            (root / "lib.rs").write_text("#[test]\nfn it_heals() {}\n", encoding="utf-8")
            for name, text in files:
                (root / name).write_text(text, encoding="utf-8")
            out = io.StringIO()
            # The script sets its streams' encoding, which StringIO hasn't.
            out.reconfigure = lambda **_: None
            with mock.patch("sys.argv", ["check_port.py", folder, *args]), contextlib.redirect_stdout(out):
                return check_port.main(), out.getvalue()

    def test_a_proven_behaviour_passes(self):
        code, out = self.run_on("| B1 | heals | docs: page | hook | host:it_heals | done |")
        self.assertEqual(code, 0, out)

    def test_a_guess_is_never_done(self):
        code, out = self.run_on("| B1 | heals for 5 s | assumed: no source | hook | host:it_heals | done |")
        self.assertEqual(code, 1)
        self.assertIn("assumed behaviour can't be 'done'", out)

    def test_a_rule_test_alone_is_not_done(self):
        code, out = self.run_on("| B1 | heals | docs: page | hook | rule:it_heals | done |")
        self.assertEqual(code, 1)
        self.assertIn("until then it is 'coded'", out)

    def test_a_named_test_must_exist(self):
        code, out = self.run_on("| B1 | heals | docs: page | hook | host:it_flies | done |")
        self.assertEqual(code, 1)
        self.assertIn("no #[test] function named it_flies", out)

    def test_a_release_names_its_differences(self):
        row = "| B1 | heals for 5 s | assumed: no source | hook | rule:it_heals | adapted |"
        files = [("LICENSE", "MIT"), ("NOTICE", "a port"), ("README.md", "# A\n")]
        code, out = self.run_on(row, "--release", files=files)
        self.assertEqual(code, 1)
        self.assertIn("not under 'Differences from the original'", out)
        files[2] = ("README.md", "# A\n\n## Differences from the original\n\n- B1: our own number.\n")
        code, out = self.run_on(row, "--release", files=files)
        self.assertEqual(code, 0, out)


class Inventory(unittest.TestCase):
    def test_a_jar_is_described_without_opening_its_code(self):
        meta = {"id": "a", "version": "1", "license": "MIT", "depends": {"minecraft": "*", "some_lib": "*"}}
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "a.jar"
            with zipfile.ZipFile(path, "w") as jar:
                jar.writestr("fabric.mod.json", json.dumps(meta))
                jar.writestr("a/Main.class", b"code")
                jar.writestr("assets/a/textures/b.png", b"")
            opened, read = [], zipfile.ZipFile.read

            def spy(jar, name, *args):
                opened.append(getattr(name, "filename", name))
                return read(jar, name, *args)

            with mock.patch.object(zipfile.ZipFile, "read", spy):
                report = inventory.inventory(path)
        self.assertEqual(opened, ["fabric.mod.json"])
        self.assertEqual((report["code_files"], report["content"]), (1, {"assets/*/textures": 1}))
        self.assertEqual((report["mods"][0]["license"], report["mods"][0]["requires"]), ("MIT", ["minecraft", "some_lib"]))


if __name__ == "__main__":
    unittest.main()
