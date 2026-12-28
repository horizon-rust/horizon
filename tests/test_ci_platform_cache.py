import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from tools.ci.platform_cache import bound


class PlatformCacheTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("cargo"), "needs cargo")
    def test_only_workspace_products_are_dropped_above_budget(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch).resolve()
            for member in ("app", "helper"):
                folder = root / member
                (folder / "src").mkdir(parents=True)
                (folder / "src/lib.rs").write_text("pub use helper::value;\n" if member == "app" else
                                                    "pub fn value() -> u8 { 1 }\n")
                manifest = f'[package]\nname="{member}"\nversion="0.1.0"\nedition="2021"\n'
                if member == "app":
                    manifest += '[dependencies]\nhelper={path="../helper"}\n'
                (folder / "Cargo.toml").write_text(manifest)
            (root / "Cargo.toml").write_text('[workspace]\nmembers=["app"]\nexclude=["helper"]\nresolver="2"\n')
            target = root / "target"
            output = subprocess.check_output(["cargo", "check", "--offline", "--target-dir", str(target),
                                              "--message-format=json"], cwd=root, text=True)
            artifacts = [json.loads(line) for line in output.splitlines()]
            paths = {m["target"]["name"]: [Path(name) for name in m["filenames"]]
                     for m in artifacts if m["reason"] == "compiler-artifact"}
            snapshot = root / "sources.json"
            snapshot.write_text("{}")
            products = paths["app"]
            self.assertTrue(products)
            bound(target, None, snapshot)
            self.assertTrue(snapshot.exists())
            self.assertTrue(all(path.exists() for path in products))
            bound(target, None, snapshot, 0)
            self.assertFalse(snapshot.exists())
            self.assertFalse(any(path.exists() for path in products))
            self.assertTrue(paths["helper"])
            self.assertTrue(all(path.exists() for path in paths["helper"]))
