#!/usr/bin/env python3
"""A tuned release build: Rust compiles the game with a recording of how it runs (profile-guided optimisation).

    rustup component add llvm-tools
    python3 tools/tuned_build.py                  # the release's four programs, in target/tuned/<platform>/release
    python3 tools/tuned_build.py --recording F    # the same with an earlier recording of this very commit

1. Builds the release's programs so that they count what they do (target/tuned/recording).
2. Plays them for a few minutes with Horizon's own benchmarks: bots on a server that explore, build and stand among
   mobs, then flights and the many-entity scenes in the game, drawn offscreen.
3. Builds the programs again with the counts. The settings are the release's own, so nothing else differs.

Needs the prepared game files (docs/parity-workflow.md) and time for two release builds. The counts name Horizon's
functions and nothing of Minecraft's. A function that this play never reaches is compiled for size, not for speed:
extend SERVER, FLIGHTS or SCENES when something that players do often is missing. What it gains: docs/tuned-build.md.
"""
import argparse
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

try:
    from . import graphics_bench, lab, stress_scenes
except ImportError:
    import graphics_bench
    import lab
    import stress_scenes

PROGRAMS = ("horizon-official", "horizon-ctl", "horizon-prepare", "horizon-server")
# Another seed than server_bench.py's default, so that measuring with that one is a fair test.
SERVER = ("--servers", "horizon", "--bots", "10", "--behaviour", "explore,build,walk", "--seed", "424242",
          "--entities", "200,20,300", "--difficulty", "hard", "--join-every", "0.5", "--warmup", "10", "--seconds", "40")
FLIGHTS = ("village", "forest", "mountain")
SCENES = ("stress_mob_ai", "stress_held", "stress_frames", "stress_chests", "stress_signs", "stress_particles")
SECONDS = 6
START_SECONDS = 300
# No optimisation across crates in the programs that only count: with it, their build needed more than 16 GB. Compiler flags
# and not cargo's setting, because cargo's settings are part of every function's name, by which the counts are found again.
COUNTING = "-Clinker-plugin-lto=no -Clto=off"
# LLVM ran out of rustc's usual stack on horizon-mod-vocab while it added the counters.
STACK = str(128 << 20)


def build(target: Path, extra: str) -> Path:
    """The release workflow's build with `extra` compiler flags; the folder the programs are in."""
    if " " in str(target):
        raise SystemExit(f"{target}: RUSTFLAGS can't hold a path with a space")
    environment = {key: value for key, value in os.environ.items() if key != "CARGO_ENCODED_RUSTFLAGS"}
    # The caller's own flags stay: Windows releases link the C runtime in.
    flags = f"{environment.get('RUSTFLAGS', '')} {extra}".strip()
    environment.update(CARGO_TARGET_DIR=str(target), RUSTFLAGS=flags, RUST_MIN_STACK=STACK)
    # With a target named, the flags stay off build scripts and macros: they only run during the build.
    command = ["cargo", "build", "--release", "--locked", "--target", host()]
    for program in PROGRAMS:
        command += ["-p", program, "--bin", program]
    subprocess.run(command, cwd=lab.ROOT, env=environment, check=True)
    folder = target / host() / "release"
    # Players, the server and the benchmarks know the official game by this name (.github/workflows/game-build.yml).
    shutil.copy2(lab.binary(folder, "horizon-official"), lab.binary(folder, "horizon-client"))
    return folder


def rustc(*arguments: str) -> str:
    return subprocess.run(["rustc", *arguments], cwd=lab.ROOT, check=True, capture_output=True, text=True).stdout.strip()


def host() -> str:
    return rustc("--print", "host-tuple")


def profdata() -> Path:
    """llvm-profdata of the compiler in use: only a tool of the same LLVM reads its counts."""
    tool = next(Path(rustc("--print", "sysroot")).glob("lib/rustlib/*/bin/llvm-profdata*"), None)
    if not tool:
        raise SystemExit("llvm-profdata is missing: rustup component add llvm-tools")
    return tool


def play_server(programs: Path, bots: Path, out: Path) -> None:
    """Bots explore new land, build and walk among mobs on a dedicated server."""
    subprocess.run([sys.executable, lab.ROOT / "tools/server_bench.py", *SERVER, "--bots-bin", bots, "--out", out],
                   cwd=lab.ROOT, env=lab.game_env(HORIZON_BENCH_BIN=programs), check=True)
    # server_bench.py notes a server that failed in its report and ends well.
    if '"error"' in out.read_text(encoding="utf-8"):
        raise SystemExit(f"a server failed while it was recorded: {out}")


def play_game(programs: Path) -> None:
    """Fly over new land, then stand in front of mobs, frames, chests, signs and particles. Not with perf_bench.py: it
    waits until no chunk is meshed any more, which a game drawn in software may never reach."""
    with lab.temp_folder("tuned-build-") as scratch:
        folder = Path(scratch)
        (folder / "options.txt").write_text(graphics_bench.OPTIONS.format(distance=8), encoding="utf-8")
        socket = folder / "control.sock"
        environment = lab.game_env()
        game = graphics_bench.Game(lab.binary(programs, "horizon-ctl"), socket, environment, folder)
        # Started here and not by horizon-ctl: the counts are only complete once the process has ended.
        process = subprocess.Popen(
            [lab.binary(programs, "horizon-client"), "--control-socket", socket, "--world", "Tuned", "--seed", graphics_bench.SEED,
             "--creative", "--render-distance", "8", "--resources", lab.RESOURCES, "--no-pause", "--weather", "clear", "--time",
             "6000", "--offscreen"], cwd=folder, env=environment, stdin=subprocess.DEVNULL)
        try:
            for _ in range(START_SECONDS):
                if process.poll() is not None or "error" not in game.run("status", check=False):
                    break
                time.sleep(1)
            game.run("wait-ready", 300)
            scenes = [scene for scene in graphics_bench.SCENES if scene[0] in FLIGHTS] + list(map(stress_scenes.scene, SCENES))
            for name, start, end, pitch in scenes:
                print(f"recording {name}", flush=True)
                game.run("tp", *start)
                game.run("wait-ready", 300)
                for line in stress_scenes.setup(name, first=name == SCENES[0]) if name in SCENES else ():
                    game.run("command", line)
                game.run("fly", *start, *end, SECONDS, pitch)
                for line in stress_scenes.cleanup(name) if name in SCENES else ():
                    game.run("command", line)
            game.run("quit")
            if process.wait(timeout=300):
                raise SystemExit(f"the game ended with {process.returncode}")
        finally:
            process.kill()
            process.wait()


def record(folder: Path, merge: Path) -> Path:
    """Build the counting programs, play them, and merge what they counted into one recording."""
    raw = folder / "counts"
    # Counts of an earlier run belong to other code.
    shutil.rmtree(raw, ignore_errors=True)
    bots = folder / "bots"
    subprocess.run(["cargo", "build", "--profile", "fast", "--locked", "-p", "horizon-bots"], cwd=lab.ROOT, check=True,
                   env={**os.environ, "CARGO_TARGET_DIR": str(bots)})
    built = build(folder / "recording", f"-Cprofile-generate={raw} {COUNTING}")
    # The server looks for the game files a few folders above itself, and the build's folder is too deep for that.
    programs = lab.ROOT / ".local/tuned-build"
    programs.mkdir(parents=True, exist_ok=True)
    for name in ("horizon-client", "horizon-ctl", "horizon-server"):
        shutil.copy2(lab.binary(built, name), programs)
    play_server(programs, lab.binary(bots / "fast", "horizon-bots"), folder / "server.json")
    play_game(programs)
    counts = sorted(raw.glob("*.profraw"))
    if not counts:
        raise SystemExit(f"nothing was counted in {raw}: the programs write it when they end in the normal way")
    recording = folder / "play.profdata"
    subprocess.run([merge, "merge", "-o", recording, *counts], check=True)
    return recording


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--recording", type=Path, help="use this recording instead of making one")
    args = parser.parse_args()
    folder = lab.cargo_target() / "tuned"
    if args.recording:
        recording = args.recording.resolve()
        if not recording.is_file():
            parser.error(f"{recording}: no such recording")
    else:
        # Asked for now, not after half an hour of building.
        merge = profdata()
        if not lab.RESOURCES.is_dir():
            parser.error(f"{lab.RESOURCES}: the game files aren't prepared (docs/parity-workflow.md)")
        recording = record(folder, merge)
    print(build(folder, f"-Cprofile-use={recording}"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
