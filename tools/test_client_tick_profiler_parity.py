#!/usr/bin/env python3
"""Compare actual Horizon client tick dispatch spans with the pinned vanilla client."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

try:
    from . import lab, oracle_harness as harness, test_rust_parity as base, vanilla_client
    from .integration_env import game_environment
except ImportError:
    import lab
    import oracle_harness as harness
    import test_rust_parity as base
    import vanilla_client
    from integration_env import game_environment


PARITY_TIER = "deep"
TEST = ("game::remote::tests::client_tick_profiler_tests::"
        "client_tick_profiler_paths_match_recorded_vanilla_fixture")
ORACLE = "VanillaClientTickProfilerOracle"
EVIDENCE = lab.LOCAL / "tick-oracle/evidence/singleplayer.jsonl"
EVIDENCE_META = EVIDENCE.with_suffix(".json")
MESA_EGL = Path("/run/opengl-driver/share/glvnd/egl_vendor.d/50_mesa.json")


def screen_env(env):
    """Run the vanilla GUI on vscreen on Linux, using Mesa EGL when available."""
    if sys.platform == "darwin" or not shutil.which("vscreen"):
        return env
    subprocess.run(["vscreen", "up"], check=False, capture_output=True)
    output = subprocess.run(["vscreen", "env"], capture_output=True, text=True, check=True).stdout
    result = dict(env)
    result.pop("DISPLAY", None)
    for match in re.finditer(r"(\w+)=(\S+)", output.split("unset")[0]):
        result[match.group(1)] = match.group(2).strip("\"'")
    if MESA_EGL.is_file():
        result["__EGL_VENDOR_LIBRARY_FILENAMES"] = str(MESA_EGL)
    return result


def oracle_inputs(lock, client_jar, asset_index, sources):
    return {
        "minecraft": lock["minecraft"]["version"],
        "client_jar_sha256": lab.digest(client_jar, "sha256"),
        "asset_index_sha1": lab.digest(asset_index, "sha1"),
        "sources_sha256": base.source_hashes(sources),
    }


def ensure_oracle(lock, client_jar, asset_index, assets, fixture, oracle_sources):
    expected = oracle_inputs(lock, client_jar, asset_index, oracle_sources)
    try:
        cached = json.loads(EVIDENCE_META.read_text(encoding="utf-8"))
        if cached == {**expected, "evidence_sha256": lab.digest(EVIDENCE, "sha256")}:
            return
    except (FileNotFoundError, json.JSONDecodeError):
        pass

    EVIDENCE.parent.mkdir(parents=True, exist_ok=True)
    env = screen_env(vanilla_client.environment())
    temporary = EVIDENCE.with_suffix(".jsonl.tmp")
    with temporary.open("w", encoding="utf-8") as output:
        subprocess.run([sys.executable, str(fixture), "--assets", str(assets)], cwd=lab.ROOT,
                       env=env, stdout=output, check=True)
    if not temporary.is_file() or not temporary.stat().st_size:
        temporary.unlink(missing_ok=True)
        raise RuntimeError("vanilla fixture produced no oracle evidence")
    temporary.replace(EVIDENCE)
    lab.write_json(EVIDENCE_META, {**expected, "evidence_sha256": lab.digest(EVIDENCE, "sha256")})


def client_inputs():
    base.verify_artifacts()
    lock, directory = lab.config()
    manifest, client_jar = lab.import_client(lock, directory)
    assets, asset_index = lab.launcher_assets(manifest)
    for artifact in lab.client_library_artifacts(manifest):
        lab.import_library(artifact, directory / "libraries/client")

    return lock, client_jar, asset_index, assets


def main():
    lock, client_jar, asset_index, assets = client_inputs()
    root = lab.ROOT
    client = root / "crates/horizon-client/src"
    fixture = root / "tools/client_tick_profiler_fixture.py"
    comparator = root / "tools/compare_client_tick_profiles.py"
    oracle = root / "mods/horizon/src/test/java/dev/horizonlab/parity" / (ORACLE + ".java")
    sources = [Path(__file__).resolve(), fixture, comparator, oracle,
               root / "tools/lab.py", root / "tools/oracle_harness.py",
               root / "tools/test_rust_parity.py", root / "tools/vanilla_client.py",
               root / "tools/integration_env.py", root / "tools/parity_harness_settings.py",
               root / "crates/horizon-client-perf/src/profiler_chart.rs",
               root / "crates/horizon-client-render/src/spans.rs",
               client / "game/network/remote/client_tick_profiler_tests.rs",
               client / "game/network/remote/tests.rs", client / "game/network/remote/tick.rs",
               client / "game/network/remote/tick_entities.rs", client / "game/network/remote/mod.rs",
               client / "game/network/remote_projectiles.rs",
               client / "game/network/remote_objects.rs", client / "game/network/remote_vehicles.rs",
               client / "game/blocks/block_entity_anims.rs", client / "game/mobs/spawner.rs",
               client / "game/mobs/ominous_item_spawner/mod.rs", client / "game/mobs/fangs.rs",
               client / "game/blocks/beacon.rs", client / "game/blocks/potent_sulfur.rs",
               root / "crates/horizon-world/src/level/pistons.rs"]
    oracle_sources = [Path(__file__).resolve(), fixture, oracle,
                      root / "tools/lab.py", root / "tools/oracle_harness.py",
                      root / "tools/test_rust_parity.py", root / "tools/vanilla_client.py",
                      root / "tools/integration_env.py"]
    hashes = base.source_hashes(sources)
    ensure_oracle(lock, client_jar, asset_index, assets, fixture, oracle_sources)

    build = lab.LOCAL / "client-tick-profiler-parity"
    build.mkdir(parents=True, exist_ok=True)
    candidate = build / "horizon.jsonl"
    report = build / "report.json"
    candidate.unlink(missing_ok=True)
    with tempfile.TemporaryDirectory(prefix="horizon-client-tick-profiler-") as tmp:
        scratch = Path(tmp)
        env = game_environment(os.environ, scratch)
        env["HORIZON_TEST_RESOURCES"] = str(Path(env.get("HORIZON_TEST_RESOURCES", lab.RESOURCES)).resolve())
        env["HORIZON_CLIENT_TICK_PROFILER_OUTPUT"] = str(candidate)
        harness.run_logged(["cargo", "test", "--locked", "-p", "horizon-client", "--lib", TEST,
                            "--", "--ignored", "--exact"], build, "horizon", env=env, timeout=7200)

    subprocess.run([sys.executable, str(comparator), "--horizon-focused", str(EVIDENCE), str(candidate)],
                   cwd=root, check=True)
    base.ensure_sources_unchanged(sources, hashes)
    lab.write_json(report, dict(minecraft=lock["minecraft"]["version"], sources_sha256=hashes,
                                client_jar_sha256=lab.digest(client_jar, "sha256"),
                                vanilla_evidence=str(EVIDENCE.relative_to(root)),
                                vanilla_evidence_sha256=lab.digest(EVIDENCE, "sha256"),
                                horizon_output_sha256=lab.digest(candidate, "sha256"),
                                scope="Actual Game client entity and block entity tick dispatch profiler paths."))
    print(f"Horizon client tick profiler paths match the pinned vanilla oracle: {report}", flush=True)


if __name__ == "__main__":
    main()
