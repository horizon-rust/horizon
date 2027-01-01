"""windows-signing.yml, windows-package.yml and windows-release.yml: SignPath's rules for the run, who holds which
secret, that the build is launcher.yml's, and that a request nobody approved leaves nothing behind."""
import datetime as dt
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

if __package__:
    from .test_launcher_workflow import BASH, Expressions
else:
    from test_launcher_workflow import BASH, Expressions

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools/ci/vendor/pyyaml-6.0.3.zip"))
import yaml  # noqa: E402

sys.path.insert(0, str(ROOT / "tools/ci"))
import windows_requests  # noqa: E402

GITHUB_HOSTED = re.compile(r"(ubuntu|windows)-(latest|\d+\.\d+|\d+|11-vs\d+-arm)")


def load(name):
    return yaml.safe_load((ROOT / ".github/workflows" / name).read_text(encoding="utf-8"))


def windows_builds(workflow):
    """What each Windows leg of `build` compiles with and checks, as GitHub would evaluate it on main."""
    job, legs = workflow["jobs"]["build"], {}
    entries = job["strategy"]["matrix"]["include"]
    if isinstance(entries, str):
        # launcher.yml's `decide` hands the entries to its jobs.
        step = next(step for step in workflow["jobs"]["decide"]["steps"] if step.get("id") == "legs")
        entries = json.loads(f"[{step['env']['BUILD_WINDOWS']}]")
    for entry in entries:
        if not entry["name"].startswith("windows"):
            continue
        ex = Expressions({
            "matrix": entry, "vars": {"HORIZON_MSA_CLIENT_ID": "client"}, "secrets": {}, "inputs": {},
            "github": {"event_name": "workflow_dispatch", "ref": "refs/heads/main"},
            "runner": {"os": "Windows", "environment": "github-hosted"},
            "needs": {"decide": {"outputs": {"version": "0.2.99", "tag": "launcher@0.2.99", "main": "true",
                                             "dry_run": "true", "hosted_macos": "true", "macos_on_intel": "false"}}}})
        env = {key: ex.template(value) for key, value in job["env"].items()}
        steps = [step for step in job["steps"] if ex.condition(step.get("if"))]
        # Bash's ${NAME:+...} parts are for macOS only, and one check goes through a variable.
        scripts = [re.sub(r"\$\{\w+:\+.*?\}(?=\s|$)", "", ex.template(step["run"])).replace('"$file"', '"$BIN/horizon-launcher.exe"')
                   for step in steps if "run" in step]
        toolchain = next(step for step in steps if "rust-toolchain" in step.get("uses", ""))
        legs[entry["name"]] = {
            "runs_on": ex.template(job["runs-on"]).strip(),
            "env": {key: str(env[key]).strip() for key in (
                "RUSTFLAGS", "BIN", "HORIZON_MSA_CLIENT_ID", "HORIZON_LAUNCHER_VERSION", "HORIZON_LAUNCHER_TAG")},
            "cargo": [line.split() for script in scripts for line in re.findall(r"^cargo .*", script, re.M)],
            "checks": {command.strip() for script in scripts
                       for command in re.findall(r"python \.\./tools/[^;\n]*", script)},
            "toolchain": (toolchain["uses"], {key: ex.template(value).strip() for key, value in toolchain["with"].items()}),
        }
    return legs


def secrets_of(job):
    return set(re.findall(r"secrets\.(\w+)", repr(job)))


def step_of(workflow, job, name):
    return next(step for step in workflow["jobs"][job]["steps"] if name in (step.get("id"), step.get("name")))


class WindowsSigning(unittest.TestCase):
    def setUp(self):
        self.signing, self.package, self.release = map(
            load, ("windows-signing.yml", "windows-package.yml", "windows-release.yml"))

    def test_the_windows_launchers_are_built_as_the_release_builds_them(self):
        ours, released = windows_builds(self.signing), windows_builds(load("launcher.yml"))
        self.assertEqual(set(ours), {"windows", "windows-arm64"})
        self.assertEqual(ours, released)
        for name, leg in ours.items():
            self.assertEqual((len(leg["cargo"]), len(leg["checks"])), (1, 3), name)

    def test_a_release_runs_launcher_ymls_tests(self):
        def script(workflow, entry):
            step = next(step for step in workflow["jobs"]["test"]["steps"] if step.get("name", "").startswith("Test every"))
            text = Expressions({"matrix": entry}).template(step["run"]).replace("\\\n", " ")
            return re.sub(r"\$\{\w+:\+.*?\}(?=\s)", "", text).split()

        for entry in self.signing["jobs"]["test"]["strategy"]["matrix"]["include"]:
            self.assertEqual(script(self.signing, entry), script(load("launcher.yml"), entry), entry["name"])

    def test_every_job_runs_on_a_github_hosted_runner(self):
        # SignPath refuses the request otherwise.
        for workflow in (self.signing, self.package):
            for name, job in workflow["jobs"].items():
                if "uses" in job:
                    self.assertEqual(job["uses"], "./.github/workflows/windows-package.yml", name)
                    continue
                for entry in (job.get("strategy") or {}).get("matrix", {}).get("include", [{}]):
                    runner = Expressions({"matrix": entry}).template(job["runs-on"])
                    self.assertRegex(runner, rf"^{GITHUB_HOSTED.pattern}$", name)

    def test_who_holds_a_secret_and_who_writes(self):
        jobs = {}
        for name, workflow in (("signing", self.signing), ("package", self.package), ("release", self.release)):
            self.assertEqual(workflow["permissions"], {"contents": "read"}, name)
            self.assertNotIn("secrets", repr({k: v for k, v in workflow.items() if k != "jobs"}), name)
            jobs |= {f"{name} {job}": body for job, body in workflow["jobs"].items()}
        self.assertEqual({name: secrets_of(job) for name, job in jobs.items() if secrets_of(job)}, {
            "signing sign": {"SIGNPATH_API_TOKEN"},
            "release collect": {"SIGNPATH_API_TOKEN"},
            "release sign": {"RELEASE_SIGNING_KEY", "RELEASE_SIGNING_KEY_NEXT"},
        })
        self.assertEqual({name: job["environment"] for name, job in jobs.items() if "environment" in job}, {
            "signing sign": "windows-signing", "release collect": "windows-signing", "release sign": "release",
            "release publish": "release"})
        writers = {name for name, job in jobs.items() if "write" in (job.get("permissions") or {}).values()}
        self.assertEqual(writers, {"signing tag", "signing untag", "release withdrawn", "release drop", "release publish"})
        for name in writers | {"signing sign", "release collect"}:
            self.assertFalse(any(step.get("uses", "").startswith(("actions/checkout@", "./")) for step in jobs[name]["steps"]),
                             f"{name} runs code from the repository")
        # The release key signs as in launcher.yml: beside one script.
        checkout, *rest = jobs["release sign"]["steps"]
        self.assertEqual(checkout["with"]["sparse-checkout"], "tools/ci/sign_release.sh")
        self.assertEqual([step["run"] for step in rest if "run" in step],
                         [step_of(load("launcher.yml"), "sign", "Sign the checksums (SHA256SUMS, SHA256SUMS.sig)")["run"]])

    def test_a_test_signing_waits_and_a_release_leaves_its_request(self):
        request = step_of(self.signing, "sign", "signpath")["with"]
        for release, expected in (("true", ("release-signing", False, "")), ("false", ("test-signing", True, "signed")),
                                  ("", ("test-signing", True, "signed"))):
            ex = Expressions({"needs": {"decide": {"outputs": {"release": release}}}})
            self.assertEqual(tuple(ex.template(request[key]) for key in (
                "signing-policy-slug", "wait-for-completion", "output-artifact-directory")), expected, release)
        self.assertIn("SIGNPATH_RELEASES == '1'", self.signing["jobs"]["decide"]["if"])
        self.assertIn("SIGNPATH_RELEASES == '1'", self.release["jobs"]["find"]["if"])

    def test_paused_releases_hold_an_approved_one_back(self):
        def looks(paused, event="schedule", releases="1", ref="refs/heads/main"):
            return bool(Expressions({"github": {"ref": ref, "event_name": event}, "vars": {
                "SIGNPATH_RELEASES": releases, "RELEASES_PAUSED": paused}}).condition(self.release["jobs"]["find"]["if"]))

        self.assertEqual([looks(""), looks("1"), looks("1", "workflow_dispatch")], [True, False, True])
        self.assertEqual([looks("", releases=""), looks("", "workflow_dispatch", ref="refs/heads/x")], [False, False])

    @unittest.skipUnless(BASH, "the step runs in bash")
    def test_a_release_needs_main_and_the_variable(self):
        script = step_of(self.signing, "decide", "mode")["run"]

        def mode(asked, ref, variable):
            with tempfile.TemporaryDirectory() as folder:
                output = Path(folder) / "output"
                output.touch()
                done = subprocess.run([BASH, "-e", "-c", script], capture_output=True, env={
                    **os.environ, "ASKED": asked, "GITHUB_REF": ref, "SIGNPATH_RELEASES": variable,
                    "GITHUB_OUTPUT": str(output)})
                return output.read_text().strip() if done.returncode == 0 else None

        self.assertEqual(mode("true", "refs/heads/main", "1"), "release=true")
        self.assertIsNone(mode("true", "refs/heads/main", ""))
        self.assertIsNone(mode("true", "refs/heads/Main", "1"))
        self.assertEqual(mode("false", "refs/heads/main", "1"), "release=false")

    def test_a_release_is_only_submitted_after_its_tests(self):
        # `!cancelled()` replaces the usual rule that every needed job passed, so the condition must say it.
        condition = self.signing["jobs"]["sign"]["if"].replace("!cancelled() && ", "")

        def submits(release, **results):
            needs = {job: {"result": results.get(job, "success")} for job in ("build", "test", "smoke", "tag")}
            return Expressions({"needs": {**needs, "decide": {"outputs": {"release": release}}}}).condition(condition)

        self.assertTrue(submits("true"))
        self.assertTrue(submits("false", test="skipped", smoke="skipped", tag="skipped"))
        self.assertFalse(submits("false", build="failure", test="skipped", smoke="skipped", tag="skipped"))
        for job in ("build", "test", "smoke", "tag"):
            for result in ("failure", "skipped"):
                self.assertFalse(submits("true", **{job: result}), f"{job} {result}")

    def test_the_package_zip_holds_the_launcher_at_its_root(self):
        # Release ZIPs hold a bare horizon-launcher.exe (launcher.yml archives from inside dist/);
        # archiving "./$EXE" from the root would store the nested signed/<arch>/ path instead.
        step = next(step for step in self.package["jobs"]["package"]["steps"] if "ZIP" in step.get("name", ""))
        script = step["run"]
        self.assertRegex(
            script,
            r'\(cd "signed/\$\{\{ matrix\.pe_arch \}\}" && 7z a "[^"]*\$\{\{ matrix\.asset \}\}" horizon-launcher\.exe\)')
        archive = next(line for line in script.splitlines() if "7z a" in line)
        self.assertNotIn("$EXE", archive)
        # The check must preserve paths (7z x), not flat-extract (7z e), which would mask a nested entry.
        self.assertNotRegex(script, r"\b7z e\b")
        self.assertRegex(script, r"\b7z x\b[^\n]*\$\{\{ matrix\.asset \}\}")
        self.assertIn("cmp check/horizon-launcher.exe", script)

    def test_package_compares_each_signed_launcher_to_its_build_before_running_it(self):
        job = self.package["jobs"]["package"]
        for leg in job["strategy"]["matrix"]["include"]:
            ex = Expressions({"matrix": leg, "inputs": {"compare_with_build": True},
                              "steps": {"file": {"outputs": {"here": "yes"}}}})
            arch = leg["pe_arch"]
            steps = [step for step in job["steps"] if ex.condition(step.get("if"))]
            execute = next(i for i, step in enumerate(steps) if "check_windows_launcher.ps1" in step.get("run", ""))
            before = steps[:execute]
            compare = next(i for i, step in enumerate(before) if "--signed-from" in step.get("run", ""))
            downloads = {ex.template(step["with"]["name"]): step["with"]["path"] for step in before[:compare]
                         if step.get("uses", "").startswith("actions/download-artifact@")}
            original = f'{downloads[f"unsigned-{arch}"]}/{arch}/horizon-launcher.exe'
            signed = f'{downloads["windows-signed"]}/{arch}/horizon-launcher.exe'
            self.assertEqual(ex.template(job["env"]["EXE"]), signed)
            command = shlex.split(ex.template(before[compare]["run"]))
            self.assertEqual(command, ["python", "tools/check_pe_arch.py", arch, "$EXE", "--signed-from", original])


class Requests(unittest.TestCase):
    NOW = dt.datetime(2026, 12, 30, 12, tzinfo=dt.timezone.utc)
    ID = "01486688-aa8b-44f3-9d15-071412df043"

    def entry(self, version, hours, request=True):
        return {"version": version, "tag": f"launcher@{version}", "ref": f"t{version}", "head": "c", "outdated": False,
                "request": self.ID + "0" if request else None, "at": self.NOW - dt.timedelta(hours=hours)}

    def test_only_the_newest_request_can_become_a_release(self):
        new, old = self.entry("0.2.9", 1), self.entry("0.2.5", 25)
        self.assertEqual(windows_requests.choose([new, old], self.NOW), (new, ["launcher@0.2.5:t0.2.5"]))
        self.assertEqual(windows_requests.choose([], self.NOW), (None, []))
        # A newer run that is still building takes nothing from the request before it.
        self.assertEqual(windows_requests.choose([self.entry("0.2.12", 0, request=False), new], self.NOW), (new, []))

    def test_a_forgotten_reservation_is_dropped_after_three_days(self):
        for request in (True, False):
            for hours, dropped in ((71, False), (73, True)):
                current, drop = windows_requests.choose([self.entry("0.2.9", hours, request)], self.NOW)
                self.assertEqual((current is not None, bool(drop)), (request and not dropped, dropped), (request, hours))

    def answers(self, tags, runs, released=(), shown=(), windows=()):
        """A GitHub with these tags ({name: (type, message, commit)}) and runs ({id: (overrides, {artifact: hour})})."""
        def get(path, *_):
            if path == "graphql":
                nodes = [{"name": name, "target": {"__typename": kind, "oid": f"tag of {name}"} | ({
                    "message": message, "tagger": {"date": "2026-12-30T08:00:00Z"}, "target": {"oid": commit}}
                    if kind == "Tag" else {})} for name, (kind, message, commit) in tags.items()]
                return {"data": {"repository": {"refs": {"nodes": nodes}, "releases": {
                    "nodes": [{"tagName": tag, "isDraft": tag not in released, "releaseAssets": {
                        "nodes": [{"name": windows_requests.WINDOWS_FILE}] if tag in windows else []}} for tag in shown]}}}}
            if "/releases/tags/" in path:
                return {} if path.split("/")[-1] in released else None
            run, artifacts = runs[int(path.split("/")[5])]
            if "/artifacts" in path:
                return {"artifacts": [{"name": name, "created_at": f"2026-12-30T{hour:02}:00:00Z"}
                                      for name, hour in artifacts.items()]}
            return {"path": ".github/workflows/windows-signing.yml", "head_branch": "main", "head_sha": "c",
                    "head_repository": {"full_name": windows_requests.REPO}, **run}
        return get

    def test_a_reservation_is_found_by_its_own_run_with_its_newest_request(self):
        request = f"signing-request.0.2.98.{self.ID}"
        found = windows_requests.reservations(self.answers(
            {"launcher@0.2.98": ("Tag", "windows-signing run 7\n", "c"),
             # launcher.yml took the number a refused request gave back.
             "launcher@0.2.97": ("Commit", "", ""),
             "launcher@0.2.96": ("Tag", "windows-signing run 6", "c"), "launcher@0.2.95": ("Tag", "windows-signing run 5", "c")},
            {7: ({}, {request + "2": 11, request + "1": 9, "windows-signed": 12, f"signing-request.0.2.90.{self.ID}3": 12})},
            released=("launcher@0.2.96", "launcher@0.2.95"), shown=("launcher@0.2.98", "launcher@0.2.96")))
        self.assertEqual([(r["tag"], r["ref"], r["head"], r["request"], r["at"].hour) for r in found],
                         [("launcher@0.2.98", "tag of launcher@0.2.98", "c", self.ID + "2", 11)])

    def test_a_slower_older_build_never_replaces_a_newer_one(self):
        found = windows_requests.reservations(self.answers(
            {f"launcher@{v}": ("Tag", f"windows-signing run {run}", "c") for v, run in (("0.2.99", 7), ("0.2.100", 8))},
            {7: ({}, {f"signing-request.0.2.99.{self.ID}1": 11}), 8: ({}, {f"signing-request.0.2.100.{self.ID}2": 10})}))
        current, drop = windows_requests.choose(found, self.NOW)
        self.assertEqual((current["tag"], drop), ("launcher@0.2.100", ["launcher@0.2.99:tag of launcher@0.2.99"]))

    def test_a_newer_windows_release_replaces_a_request_and_a_newer_linux_one_does_not(self):
        out = ("launcher@0.2.100",)
        for windows, replaced in ((out, True), ((), False)):
            found = windows_requests.reservations(self.answers(
                {"launcher@0.2.99": ("Tag", "windows-signing run 7", "c")},
                {7: ({}, {f"signing-request.0.2.99.{self.ID}1": 11})}, released=out, shown=out, windows=windows))
            current, drop = windows_requests.choose(found, self.NOW)
            self.assertEqual((current is None, bool(drop)), (replaced, replaced), windows)

    def test_a_request_from_before_the_tag_was_made_again_does_not_count(self):
        found = windows_requests.reservations(self.answers(
            {"launcher@0.2.98": ("Tag", "windows-signing run 7", "c")}, {7: ({}, {f"signing-request.0.2.98.{self.ID}1": 7})}))
        self.assertEqual(windows_requests.choose(found, self.NOW), (None, []))
        self.assertIsNone(found[0]["request"])

    def test_reservations_come_from_this_repositorys_main_only(self):
        tags = {"launcher@0.2.98": ("Tag", "windows-signing run 7", "c")}
        for run in ({"head_branch": "other"}, {"head_repository": {"full_name": "someone/horizon"}}, {"head_sha": "d"},
                    {"path": ".github/workflows/checks.yml"}):
            self.assertEqual(windows_requests.reservations(self.answers(tags, {7: (run, {})})), [], run)


@unittest.skipUnless(BASH, "the steps run in bash")
class ReleaseSteps(unittest.TestCase):
    def test_a_refused_request_gives_its_tag_back_and_a_published_release_keeps_it(self):
        script = load("windows-release.yml")["jobs"]["drop"]["steps"][0]["run"]
        fake = """
            gh() {
              case "$*" in
                *"-X DELETE"*"/git/refs/tags/"*) rm "tags/${!###*/}" ;;
                *"/releases/tags/"*)
                  [[ -f api-down ]] && { echo "gh: Server Error (HTTP 502)" >&2; return 1; }
                  [[ -f "released/${!###*/}" ]] || { echo "gh: Not Found (HTTP 404)" >&2; return 1; } ;;
                *"/git/ref/tags/"*) set -- "$2"; cat "tags/${1##*/}" ;;
                *"--paginate"*"/releases --jq"*)
                  for draft in $(ls drafts); do [[ "$*" == *"${draft##*/}"* ]] && echo 1; done; true ;;
                *) echo "unexpected: $*" >&2; return 1 ;;
              esac
            }
        """

        def drafts(folder):
            step = load("windows-release.yml")["jobs"]["withdrawn"]["steps"][0]["run"]
            subprocess.run([BASH, "-e", "-c", fake + step], cwd=folder, check=True, env={
                **os.environ, "GH_REPO": "o/r", "TAG": "new", "GITHUB_OUTPUT": "output", "GITHUB_STEP_SUMMARY": "summary"})
            return (folder / "output").read_text().strip()

        def drop(folder, status, drop=""):
            return subprocess.run([BASH, "-e", "-c", fake + script], cwd=folder, capture_output=True, env={
                **os.environ, "GH_REPO": "o/r", "CURRENT": "new:mine", "DROP": drop, "STATUS": status,
                "GITHUB_STEP_SUMMARY": "summary"}).returncode

        for status, drops, released, down, left in (
                ("Denied", "", [], False, ["old"]),
                # The number belongs to another run by now.
                ("Denied", "old:theirs", [], False, ["old"]),
                ("Failed", "", [], False, ["old"]),
                ("Canceled", "old:mine", [], False, []),
                # Still waiting, or done: only what `find` gave up goes.
                ("WaitingForApproval", "old:mine", [], False, ["new"]),
                ("Completed", "old:mine", [], False, ["new"]),
                ("Denied", "old:mine", ["new", "old"], False, ["new", "old"]),
                ("Denied", "old:mine", [], True, ["new", "old"])):
            with self.subTest(status=status, drop=drops, released=released, down=down), \
                    tempfile.TemporaryDirectory() as temporary:
                folder = Path(temporary)
                for name in ("tags", "released", "drafts"):
                    (folder / name).mkdir()
                for tag in ("new", "old"):
                    (folder / "tags" / tag).write_text("mine")
                for tag in released:
                    (folder / "released" / tag).touch()
                if down:
                    (folder / "api-down").touch()
                self.assertEqual(drop(folder, status, drops) != 0, down)
                self.assertEqual(sorted(path.name for path in (folder / "tags").iterdir()), left)
                if down or "new" not in left or status != "Completed":
                    continue
                # The release was taken back: it isn't published again, and it keeps its tag.
                self.assertEqual(drafts(folder), "drafts=0")
                (folder / "drafts/new").touch()
                (folder / "output").unlink()
                self.assertEqual(drafts(folder), "drafts=1")
                self.assertEqual(drop(folder, "Denied"), 0)
                self.assertEqual([path.name for path in (folder / "tags").iterdir()], ["new"])

    def test_a_file_signpath_did_not_sign_is_never_published(self):
        script = step_of(load("windows-release.yml"), "check", "Each file is the one SignPath signed, byte for byte")["run"]
        for arches, spoiled in ((("x64", "arm64"), None), (("x64",), None), (("x64", "arm64"), "setup"),
                                (("x64", "arm64"), "zip"), (("x64",), "setup")):
            with self.subTest(arches=arches, spoiled=spoiled), tempfile.TemporaryDirectory() as temporary:
                folder = Path(temporary)
                (folder / "dist").mkdir()
                for arch in arches:
                    signed = f"signed {arch}".encode()
                    (folder / "signed" / arch).mkdir(parents=True)
                    (folder / "signed" / arch / "horizon-launcher.exe").write_bytes(signed)
                    last = arch == arches[-1]
                    suffix = "" if arch == "x64" else "-arm64"
                    (folder / f"dist/horizon-launcher-setup{suffix}.exe").write_bytes(
                        b"unsigned" if last and spoiled == "setup" else signed)
                    with zipfile.ZipFile(folder / f"dist/horizon-launcher-windows-{arch}.zip", "w") as archive:
                        archive.writestr("horizon-launcher.exe", b"unsigned" if last and spoiled == "zip" else signed)
                done = subprocess.run([BASH, "-e", "-c", script], cwd=folder, capture_output=True)
                self.assertEqual(done.returncode == 0, spoiled is None, done.stderr)


if __name__ == "__main__":
    unittest.main()
