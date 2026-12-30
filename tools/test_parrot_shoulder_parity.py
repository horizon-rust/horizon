#!/usr/bin/env python3
"""Compare shoulder parrot imitation of a nearby dragon with pinned vanilla.

The Java oracle invokes ServerPlayer.playShoulderEntityAmbientSound for nearby
ender dragons, happy ghasts, silent candidates and a far dragon, recording the
sound packet and both random streams. The Rust probe near the daily shoulder
regression test runs the same rows through horizon-client's shoulder tick and
requires identical events, volumes and pitches.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

try:
    from . import lab
    from .integration_env import game_environment
except ImportError:
    import lab
    from integration_env import game_environment


def main():
    work = Path(tempfile.mkdtemp(prefix="parrot-shoulder-", dir=lab.LOCAL))
    env = game_environment(os.environ, work)
    env["JAVA_TOOL_OPTIONS"] = env.get("JAVA_TOOL_OPTIONS", "") + " -Dhorizon.parrotShoulderReference=true"
    subprocess.run([sys.executable, str(lab.ROOT / "tools/test_command_exec_parity.py"),
                    "--only", "scoreboard", "--reference-only", "--work-dir", str(work)],
                   cwd=lab.ROOT, env=env, check=True)
    reference = work / "parrot-shoulder-reference.json"
    rows = json.loads(reference.read_text())
    if len(rows) != 36:
        raise SystemExit("vanilla parrot shoulder fixture must cover 36 cases")
    if not any(r["case"] == "dragon"
               and r["event"] == "minecraft:entity.parrot.imitate.ender_dragon"
               for r in rows):
        raise SystemExit("vanilla fixture did not imitate a nearby dragon")
    if any(r["event"] == "minecraft:entity.parrot.imitate.happy_ghast" for r in rows):
        raise SystemExit("vanilla fixture imitated a happy ghast")
    env["HORIZON_PARROT_SHOULDER_REFERENCE"] = str(reference)
    env["HORIZON_TEST_RESOURCES"] = os.environ.get("HORIZON_TEST_RESOURCES", str(lab.RESOURCES))
    subprocess.run(["cargo", "test", "--locked", "--no-default-features",
                    "-p", "horizon-client", "--lib",
                    "game::shoulders::mod_parrot_tests::shoulder_parrot_imitation_matches_vanilla",
                    "--", "--exact", "--ignored"], cwd=lab.ROOT, env=env, check=True)
    print("Parrot shoulder: 36 nearby-dragon, silent, far and happy-ghast cases match vanilla")


if __name__ == "__main__":
    main()
