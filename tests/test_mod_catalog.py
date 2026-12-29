import hashlib
from pathlib import Path
import tempfile
import unittest
import zipfile

from tools.ci import confirm_catalog, mod_catalog as catalog, nightly_mod_compat as compat


def version(digest, **fields):
    return dict(version=digest, file=dict(sha256=digest * 64, size=1, url="https://example.org"), **fields)


class CatalogTests(unittest.TestCase):
    def test_selects_first_eligible_file_even_on_ties_and_skips_revoked_projects(self):
        index = {"projects": [
            dict(id="old", kind="mod", versions=[version("b")]),
            dict(id="new", kind="native-mod", versions=[version("a"), version("b", yanked=True),
                                                        version("c"), version("d")]),
            dict(id="pack", kind="modpack", versions=[version("f")]),
        ], "revoked": [{"id": "old"}, {"id": "new", "sha256": "a" * 64}]}
        self.assertEqual([(r["id"], r["version"]) for r in catalog.current(index)], [("new", "c")])

    def test_no_table_names_survive_without_the_package_but_not_comments_or_strings(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package = root / "example.hmod"
            with zipfile.ZipFile(package, "w") as archive:
                archive.writestr("horizon-mod.toml", 'id="example"\nversion="1"\napi="0.2"\n[native]\nhorizon="a"')
                archive.writestr("Cargo.toml", '[package]\nname="example"')
                archive.writestr("src/lib.rs", 'fn f(x: Old) { x.changed(); /* Private */ log("Secret"); }')
            digest = hashlib.sha256(package.read_bytes()).hexdigest()
            row = dict(id="example", version="1", size=package.stat().st_size, sha256=digest,
                       url=catalog.mod_impact.REGISTRY + "/releases/download/tag/file")
            pinned = root / f"{digest}.hmod"
            package.rename(pinned)
            catalog.metadata(row, root, root, None)
            pinned.unlink()
            words = catalog.metadata(row, root, root, None)["names"]
            self.assertIn("changed", words)
            self.assertNotIn("Private", words)
            self.assertNotIn("Secret", words)
            self.assertEqual(list(root.rglob("*.rs")), [])

    def test_required_dependency_can_break_a_clean_table_but_a_patch_is_out_of_scope(self):
        rows = [dict(id="user", requires=["covers"], status="fits", flag=False),
                dict(id="covers", requires=["library"], status="fits", flag=False),
                dict(id="library", status="uncertain", flag=True),
                dict(id="patch", requires=["library"], status="patch", flag=False)]
        catalog.propagate(rows)
        self.assertEqual([row["id"] for row in rows if row["flag"]], ["user", "covers", "library"])
        self.assertEqual(rows[0]["status"], "uncertain")

    def test_only_a_repeat_failure_after_a_working_baseline_is_a_regression(self):
        before = compat.Nightly("before", "a" * 40, "26.3")
        after = compat.Nightly("after", "b" * 40, "26.4.1")
        for outcomes, status, blocks in [
            (["failed", "failed", "built"], "breaks", True),
            (["failed", "failed", "failed"], "breaks", False),
            (["failed", "failed", "unavailable"], "breaks", False),
            (["failed", "built"], "uncertain", False),
            (["unavailable"], "uncertain", False),
            (["built"], "works", False),
        ]:
            with self.subTest(outcomes=outcomes):
                row = {"kind": "wasm"}
                answers = iter(outcomes)

                def probe(build):
                    return compat.Result("example", next(answers), "changed call")

                result, _ = confirm_catalog.confirm(row, probe, before, after)
                self.assertEqual(result, status)
                self.assertEqual(row.get("regression", False), blocks)
                if blocks:
                    self.assertEqual(row["attempts"][-1]["commit"], before.commit)
