"""Registry-wide warnings for native mod API changes."""
import hashlib
import io
from pathlib import Path
import tempfile
import unittest
import zipfile

from tools.ci import mod_impact as impact


def package(source):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as archive:
        archive.writestr("src/lib.rs", source)
    return data


class ModImpactTests(unittest.TestCase):
    def test_only_full_literals_break_on_a_new_field(self):
        screen = {"hash": "type", "kind": "struct", "fields_hash": "old"}
        changes = impact.changes({"type:Screen": screen}, {"type:Screen": dict(screen, fields_hash="new")})
        self.assertEqual(impact.matches(package("Screen { width: w }"), changes), {"type:Screen"})
        self.assertFalse(impact.matches(package("Screen { width: w, ..base }"), changes))
        self.assertFalse(impact.matches(package("fn draw(screen: &Screen) {}"), changes))

    def test_removed_and_changed_but_not_added(self):
        before = {"hook:enter": {"hash": "a"}, "method:Host::draw": {"hash": "b"}}
        after = {"hook:leave": {"hash": "a"}, "method:Host::draw": {"hash": "c"}}
        changes = impact.changes(before, after)
        self.assertEqual(impact.matches(package("fn enter() { host.draw(); }"), changes), set(before))
        self.assertFalse(impact.matches(package('// enter\n let redraw = "draw";'), changes))

    def test_usage_table_distinguishes_same_named_methods_and_struct_reads(self):
        data = package("other.draw();")
        with zipfile.ZipFile(data, "a") as archive:
            archive.writestr("uses.json", '{"schema":1,"entries":[{"id":"method:Other::draw"},'
                                          '{"id":"type:Screen","built":"none"}]}')
        changed = {"method:Host::draw": "removed", "method:Other::draw": "changed", "type:Screen": "fields changed"}
        self.assertEqual(impact.matches(data, changed), {"method:Other::draw"})

    def test_newest_available_version_and_a_damaged_package(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "mods").mkdir()
            (root / "revoked.toml").write_text('[[revoked]]\nid="good"\nsha256="' + "a" * 64 + '"')
            for name, data in [("good", package("fn enter() {}").getvalue()), ("broken", b"invalid")]:
                digest = hashlib.sha256(data).hexdigest()
                (root / f"{digest}.hmod").write_bytes(data)
                versions = [("1", "b" * 64, False), ("4", "a" * 64, False), ("2", digest, False), ("3", "c" * 64, True)]
                if name == "broken":
                    versions = [versions[2]]
                (root / "mods" / f"{name}.toml").write_text(
                    f'id="{name}"\nkind="native-mod"\n' + "".join(
                        f'[[versions]]\nversion="{v}"\npublished="2026-01-0{v}"\nfile="mod.hmod"\n'
                        f'sha256="{sha}"\nyanked={str(yanked).lower()}\n' for v, sha, yanked in versions))
            mods = list(impact.packages(root))
            self.assertTrue(mods[1]["url"].endswith("/good-2/mod.hmod"))
            text = impact.scan(mods, root, {"hook:enter": "removed"})
            self.assertIn("removed hook:enter — good", text)
            self.assertIn("unchecked packages (1) — broken", text)
