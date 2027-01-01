#!/usr/bin/env python3
"""A live dedicated-server check with a local server SDK and prepared resources.

python3 tools/ci/mixin_reload_check.py LAUNCHER SDK RESOURCES
SDK is the output of tools/prebuilt_game.py build --server from this checkout.
Run only with trusted local code. The temporary server accepts the game EULA.
"""
import argparse
import contextlib
import hashlib
import json
import sys
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import lab

ALPHA = ROOT / "tools/ci/fn-replace-check/alpha"


def control(path, line):
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(30)
        client.connect(str(path))
        client.sendall((line + "\n").encode())
        with client.makefile() as replies:
            return json.loads(replies.readline())


@contextlib.contextmanager
def server(engine, work, env, resources, enabled):
    endpoint = work / "control.sock"
    args = [engine / "horizon-engine", "--resources", resources, "--game-dir", work,
            "--control-socket", endpoint]
    if enabled:
        args.append("--allow-mixin-reload")
    args.extend(["--dedicated", "--nogui"])
    with subprocess.Popen(args, cwd=work, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, errors="replace") as process:
        ready = threading.Event()
        log = []

        def output():
            for line in process.stdout:
                log.append(line)
                if "For help, type" in line:
                    # This console command runs after the startup endpoint hands
                    # control to the tick loop. Wait for its feedback, not a timer.
                    process.stdin.write("say reload-check-ready\n")
                    process.stdin.flush()
                if "reload-check-ready" in line:
                    ready.set()
            ready.set()

        reader = threading.Thread(target=output, daemon=True)
        reader.start()
        try:
            if not ready.wait(180) or not any("reload-check-ready" in line for line in log):
                raise RuntimeError("server failed to start\n" + "".join(log[-60:]))
            yield endpoint
        finally:
            if process.poll() is None:
                try:
                    process.stdin.write("stop\n")
                    process.stdin.flush()
                    process.wait(timeout=60)
                except (BrokenPipeError, subprocess.TimeoutExpired):
                    process.kill()
            reader.join(timeout=10)
        assert process.returncode == 0, "".join(log[-60:])


def exercise(launcher, root, env, resources):
    work, engine, mods = root / "game", root / "engine", root / "mods"
    work.mkdir(exist_ok=True)
    (work / "eula.txt").write_text("eula=true\n")
    (work / "server.properties").write_text(
        "server-ip=127.0.0.1\nserver-port=0\nview-distance=2\nsimulation-distance=2\n")
    package = mods / "fnr_alpha"
    manifest = package / "horizon-mod.toml"
    original = manifest.read_text()
    helper = package / "src/mixins/overwrite.rs"
    library = package / "src/lib.rs"
    before = library.read_text()
    record = (engine / "native-mods.json").read_bytes()
    images = {row["mod"]: row for row in json.loads(record)["libraries"]}

    with server(engine, work, env, resources, False) as endpoint:
        assert "--allow-mixin-reload" in control(endpoint, "reload-mixins info")["error"]
        assert "OVERWRITE by fnr_alpha" in str(control(endpoint, "console tick query"))

    with server(engine, work, env, resources, True) as endpoint:
        def query():
            return " ".join(control(endpoint, "console tick query")["output"])

        def reload(refusal=None):
            start = time.monotonic()
            result = subprocess.run([launcher, "native-build", mods, "--reload-mixins", endpoint,
                                     "--trust-native-code"], env=env, cwd=work,
                                    capture_output=True, text=True, timeout=180)
            if refusal:
                assert result.returncode and refusal in result.stderr, result
            else:
                assert result.returncode == 0, result.stderr
            reply = query()
            print(f"{time.monotonic() - start:.3f} s from command to observed output: {reply}")
            return reply

        assert "OVERWRITE by fnr_alpha" in query()
        helper.write_text(helper.read_text().replace("OVERWRITE by fnr_alpha", "updated helper"))
        assert "updated helper" in reload()
        library.write_text(before + "\npub fn new_registration() {}\n")
        assert "updated helper" in reload("restart to apply")
        library.write_text(before)

        manifest.write_text(original + """
[[native.loop]]
id = "count"
loop = "block_entities.tick"
helper = "src/mixins/overwrite.rs"
with = "Count"
""")
        assert "updated helper" in reload("restart to apply")
        # A bad mixin is refused by the same pin check as a normal build.
        manifest.write_text(re.sub(r'fingerprint = "[a-f0-9]+"', 'fingerprint = "' + "0" * 64 + '"', original))
        assert "updated helper" in reload("E_MIXIN_OVERWRITE_FINGERPRINT")
        manifest.write_text(original)

        info = control(endpoint, "reload-mixins info")
        row = images["horizon_patch"]
        bad = dict(row, file="horizon-reload-corrupt.so")
        (engine / bad["file"]).write_bytes(b"corrupt")
        request = {"startup": info["startup"], "patch": bad}
        assert "hash mismatch" in control(endpoint, "reload-mixins " + json.dumps(request))["error"]
        assert "updated helper" in query()
        bad["identity"] = bad["identity"].replace("horizon_patch 0", "horizon_patch 1")
        assert "running build" in control(endpoint, "reload-mixins " + json.dumps(request))["error"]
        assert "updated helper" in query()

        # Correct hash, wrong embedded identity. The game must check the
        # actual library before resolving or running its plan.
        other = images["fnr_alpha"]
        bad.update(file="horizon-reload-wrong.so", identity=row["identity"], sha256=other["sha256"])
        shutil.copyfile(engine / other["file"], engine / bad["file"])
        assert "identity" in control(endpoint, "reload-mixins " + json.dumps(request))["error"]
        assert "updated helper" in query()

        # Remove just the overwrite, then add it back with a new helper.
        # Clearing the entire set must also restore this observable target,
        # even with the newly introduced helper still on disk.
        manifest.write_text(original.rsplit("[[native.mixin]]", 1)[0])
        vanilla = reload()
        assert "50.0" in vanilla and "updated helper" not in vanilla, vanilla
        alternate = helper.with_name("alternate.rs")
        alternate.write_text(helper.read_text().replace("updated helper", "alternate helper"))
        manifest.write_text(original.replace("mixins/overwrite.rs", "mixins/alternate.rs"))
        assert "alternate helper" in reload()
        manifest.write_text(original.split("[[native.mixin]]", 1)[0])
        cleared = reload()
        assert "50.0" in cleared and "alternate helper" not in cleared, cleared
        manifest.write_text(original)
        helper.write_text(helper.read_text().replace("updated helper", "third helper"))
        assert "third helper" in reload()
        assert (engine / "native-mods.json").read_bytes() == record
        for image in images.values():
            assert hashlib.sha256((engine / image["file"]).read_bytes()).hexdigest() == image["sha256"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ["launcher", "sdk", "resources"]:
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    launcher, sdk, resources = args.launcher.resolve(), args.sdk.resolve(), args.resources.resolve()
    metadata = json.loads((sdk / "horizon-prebuilt.json").read_text())
    revision = metadata["commit"]
    assert metadata["side"] == "server" and re.fullmatch("[0-9a-f]{40}", revision)
    game = json.loads((ROOT / "research-lock.json").read_text())["minecraft"]["version"]
    pin = (ROOT / "crates/horizon-mod-package/src/mixins_tool.rs").read_text()
    mixins = re.search(r'pub const REV: &str = "(\w+)";', pin)[1]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        env = lab.game_env(HORIZON_LAUNCHER_DEVELOPER_SDK=sdk, HORIZON_TELEMETRY_URL="off")
        for name in ["HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
                     "HORIZON_LAUNCHER_TRASH", "HORIZON_LAUNCHER_CLIPBOARD", "HORIZON_LAUNCHER_DESKTOP"]:
            (root / name).mkdir()
            env[name] = str(root / name)
        base = root / "HORIZON_LAUNCHER_HOME/versions/developer-reload"
        shutil.copytree(resources, base / ".local/horizon-client" / game)
        (base / ".installed").touch()
        (base / "developer.json").write_text(json.dumps({"revision": revision}))
        with (base / "developer-source.tar").open("wb") as archive:
            subprocess.run(["git", "archive", revision], cwd=ROOT, stdout=archive, check=True)
        mod = root / "mods/fnr_alpha"
        shutil.copytree(ALPHA, mod)
        manifest = mod / "horizon-mod.toml"
        text = manifest.read_text().replace('"GAME"', f'"{game}"').replace('horizon = "HEAD"', f'horizon = "{revision}"')
        text = text.replace('"MIXINS"', f'"{mixins}"')
        manifest.write_text(text)
        subprocess.run([launcher, "native-build", root / "mods", "--version", base.name,
                        "--server-output", root / "engine", "--trust-native-code"], cwd=root, env=env, check=True)
        exercise(launcher, root, env, resources)


if __name__ == "__main__":
    main()
