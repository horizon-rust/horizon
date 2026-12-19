"""The published server Docker image (issue #19271): native per-arch builds, GHCR tags and scoped tokens.

The workflow is a machine-consumed contract (docs/hosting.md, section 9 names the image and its tags), so
these tests pin its triggers, runners, permissions and the nightly-build call, not its comments.
`tests/test_ci_pinned_actions.py` and `tests/test_ci_call_permissions.py` cover the pinning and the caller
grant in general.
"""
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools/ci/vendor/pyyaml-6.0.3.zip"))
import yaml

IMAGE = "ghcr.io/horizon-rust/horizon-server"

BASH = shutil.which("bash")
POSIX_BASH = BASH is not None and not (
    os.name == "nt" and os.path.basename(os.path.dirname(os.path.normcase(BASH))).lower() in
    ("system32", "windowsapps"))


def load(name):
    return yaml.safe_load((ROOT / ".github/workflows" / name).read_text(encoding="utf-8"))


def triggers(workflow):
    # PyYAML reads the bare `on:` key as boolean True.
    return workflow.get("on", workflow.get(True)) or {}


class DockerServerWorkflowTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.workflow = load("docker-server.yml")
        cls.jobs = cls.workflow["jobs"]

    def test_it_runs_as_a_call_a_hand_start_and_a_stable_tag(self):
        on = triggers(self.workflow)
        self.assertEqual(set(on), {"workflow_call", "workflow_dispatch", "push"})
        self.assertEqual(on["push"], {"tags": ["v*"]})
        call = on["workflow_call"]["inputs"]
        self.assertEqual({name: spec.get("required") for name, spec in call.items()},
                         {"ref": True, "primary_tag": True, "moving_tags": False, "publish": True})
        self.assertFalse(on["workflow_dispatch"]["inputs"]["publish"]["default"])

    def test_each_architecture_builds_natively_for_linux(self):
        matrix = self.jobs["build"]["strategy"]["matrix"]["include"]
        self.assertEqual(
            [(leg["arch"], leg["platform"], leg["runner"]) for leg in matrix],
            [("amd64", "linux/amd64", "ubuntu-latest"),
             ("arm64", "linux/arm64", "ubuntu-22.04-arm")])
        self.assertFalse(self.jobs["build"]["strategy"]["fail-fast"])
        steps = self.jobs["build"]["steps"]
        build = next(step for step in steps if str(step.get("uses", "")).startswith("docker/build-push-action@"))
        self.assertEqual(build["with"]["file"], "packaging/server/Dockerfile")
        self.assertEqual(build["with"]["outputs"].split(",")[0], "type=docker")
        self.assertIn(IMAGE, build["with"]["tags"])
        self.assertNotIn("setup-qemu", "\n".join(str(step.get("uses", "")) for step in steps))

    def test_only_the_publish_job_can_write_packages(self):
        self.assertEqual(self.workflow["permissions"], {"contents": "read"})
        self.assertEqual(self.jobs["plan"]["permissions"], {"contents": "read"})
        # The jobs that compile the commit hold no registry token at all.
        self.assertEqual(self.jobs["build"]["permissions"], {"contents": "read"})
        checkout = self.jobs["build"]["steps"][0]
        self.assertEqual(checkout["with"]["persist-credentials"], False)
        # Only the job that loads the finished tars (and runs nothing from them) may push.
        self.assertEqual(self.jobs["publish"]["permissions"], {"packages": "write"})
        self.assertEqual(self.jobs["publish"]["needs"], ["plan", "build"])
        self.assertNotIn("checkout", "\n".join(str(step.get("uses", "")) for step in self.jobs["publish"]["steps"]))

    def plan(self, ok=True, **env):
        step = next(step for step in self.jobs["plan"]["steps"] if step.get("id") == "plan")
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder) / "output"
            defaults = dict(EVENT_NAME="", SHA="d" * 40, REF_NAME="", CALL_REF="", CALL_PRIMARY_TAG="",
                            CALL_MOVING_TAGS="", CALL_PUBLISH="", DISPATCH_PUBLISH="", DISPATCH_TAG="",
                            GITHUB_OUTPUT=str(out), GITHUB_STEP_SUMMARY=str(Path(folder) / "summary"))
            full = {**os.environ, **defaults, **env}
            result = subprocess.run([BASH, "-e", "-c", step["run"]], env=full, text=True, capture_output=True)
            self.assertEqual(result.returncode == 0, ok, result.stdout + result.stderr)
            if not ok:
                return result.stdout + result.stderr
            return dict(line.split("=", 1) for line in out.read_text().splitlines())

    @unittest.skipUnless(POSIX_BASH, "the plan step is bash")
    def test_a_called_run_reads_the_call_inputs_whatever_its_caller_event(self):
        # A reusable workflow inherits its caller's event name, so a Nightly's call can
        # arrive as workflow_dispatch and must still publish the picked commit and tags.
        self.assertEqual(
            self.plan(EVENT_NAME="workflow_dispatch", CALL_REF="a" * 40,
                      CALL_PRIMARY_TAG="nightly-2026-11-12-b1c2d3e", CALL_MOVING_TAGS="nightly,latest",
                      CALL_PUBLISH="true", DISPATCH_PUBLISH="false"),
            {"publish": "true", "ref": "a" * 40, "primary_tag": "nightly-2026-11-12-b1c2d3e",
             "moving_tags": "nightly,latest"})
        # A direct dispatch keeps its own default: build only, no moving tags.
        self.assertEqual(
            self.plan(EVENT_NAME="workflow_dispatch", DISPATCH_PUBLISH="false"),
            {"publish": "false", "ref": "d" * 40, "primary_tag": "sha-ddddddd", "moving_tags": ""})

    @unittest.skipUnless(POSIX_BASH, "the plan step is bash")
    def test_the_primary_tag_leaves_room_for_the_architecture_suffix(self):
        # 123 characters pass alone but make a 129-character per-architecture tag.
        error = self.plan(ok=False, EVENT_NAME="workflow_dispatch", DISPATCH_PUBLISH="true",
                         DISPATCH_TAG="a" * 123)
        self.assertIn("bad image tag", error)
        self.assertEqual(
            self.plan(EVENT_NAME="workflow_dispatch", DISPATCH_PUBLISH="true", DISPATCH_TAG="a" * 122)
            ["primary_tag"], "a" * 122)

    def test_the_nightly_call_publishes_the_signed_version_after_publish(self):
        nightly = load("nightly-build.yml")
        job = nightly["jobs"]["docker-server"]
        self.assertEqual(job["uses"], "./.github/workflows/docker-server.yml")
        self.assertEqual(job["needs"], ["pick", "publish"])
        self.assertEqual(job["permissions"], {"contents": "read", "packages": "write"})
        withs = job["with"]
        self.assertEqual(withs["publish"], True)
        self.assertEqual(withs["moving_tags"], "nightly,latest")
        self.assertEqual(withs["primary_tag"],
                         "nightly-${{ needs.pick.outputs.date }}-${{ needs.pick.outputs.short }}")
        self.assertEqual(withs["ref"], "${{ needs.pick.outputs.sha }}")
        self.assertIn("dry_run != 'true'", job["if"])


if __name__ == "__main__":
    unittest.main()