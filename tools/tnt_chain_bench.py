#!/usr/bin/env python3
r"""Measure a single-point TNT chain in a disposable creative world.

python3 tools/tnt_chain_bench.py --client target/fast/horizon-client \
    --resources .local/horizon-client/26.4.1 --side 10 --out /tmp/tnt-10

Use a fresh output directory per run. Compare the same build settings and GPU.
Offscreen throughput excludes presentation. Use --windowed for player FPS.
The CSV uses reply timestamps and counter deltas. A slow reply spans the stall.
Ticks are client updates, not server TPS. Active TNT is a sampled count, not
the total exploded. Completion means the chain subsided, not that every block
exploded. Large cubes can stall the client or exhaust memory. Start small.
"""

import argparse
import csv
import hashlib
import json
import subprocess
import tempfile
import time
from pathlib import Path

if __package__:
    from . import lab, perf_bench as bench
else:
    import lab
    import perf_bench as bench


def slabs(side):
    """Inclusive boxes of at most 32768 blocks, centered below the camera axis."""
    lo = -(side // 2)
    hi = lo + side - 1
    depth = 32768 // (side * side)
    for y in range(lo, hi + 1, depth):
        yield lo, 200 + y, lo, hi, 200 + min(hi, y + depth - 1), hi


def setup(control, side):
    bench.wait_loaded(control, lambda p: True, 120, bench.view_chunks(12))
    control("setblock 0 198 96 obsidian")
    control("tp 0.5 199 96.5")
    control("look-at 0 200 0")
    bench.wait_loaded(control, lambda p: abs(p[2] - 96.5) < 1, 120, bench.view_chunks(12))
    placed = 0
    for box in slabs(side):
        placed += control("fill " + " ".join(map(str, box)) + " tnt", timeout=30)["count"]
    if placed != side**3:
        raise RuntimeError(f"placed {placed} of {side**3} TNT")
    time.sleep(2)


def rates(first, last):
    seconds = last[0] - first[0]
    return [(last[i] - first[i]) / seconds for i in (1, 2)]


def sample(control, origin, timeout):
    status = control("status", timeout=timeout)
    elapsed = time.monotonic() - origin
    if status["screen"] != "playing":
        raise RuntimeError(f"unexpected screen: {status['screen']}")
    active = status["server"]["entities"].get("minecraft:tnt", 0)
    return (elapsed, status["frames"], status["ticks"], active)


def measure(control, side, limit, stream, report):
    writer = csv.writer(stream)
    writer.writerow(["seconds", "frames", "client_ticks", "active_tnt", "fps", "client_ticks_s"])

    def record(point, previous):
        interval = rates(previous, point) if previous else ["", ""]
        writer.writerow([*point, *interval])
        stream.flush()

    # The final baseline reply immediately precedes the ignition request.
    baseline = []
    start = time.monotonic()
    while not baseline or baseline[-1][0] < 3:
        if baseline:
            time.sleep(0.2)
        baseline.append(sample(control, start, 10))
        if baseline[-1][3]:
            raise RuntimeError("TNT primed before ignition")
    report["baseline_fps"] = rates(baseline[0], baseline[-1])[0]
    origin = time.monotonic()
    previous = None
    for seconds, *counts in baseline:
        point = (seconds + start - origin, *counts)
        record(point, previous)
        previous = point
    control(f"setblock 0 200 {(side + 1) // 2} redstone_block", timeout=5)
    # Avoid a tiny, noisy interval between the final baseline and the ignition reply.
    time.sleep(max(0, 0.2 - (time.monotonic() - origin)))
    chain_start = quiet_start = None
    primed = False
    while True:
        remaining = limit - (time.monotonic() - origin)
        if remaining <= 0:
            raise TimeoutError("chain did not settle before deadline")
        point = sample(control, origin, min(10, remaining))
        record(point, previous)
        elapsed, _, ticks, active = point
        report["last_sample_s"] = elapsed
        report["peak_active"] = max(active, report.get("peak_active", 0))
        if active:
            primed = True
            quiet_start = None
            report["last_active_s"] = elapsed
        elif not primed and elapsed > 2:
            raise RuntimeError("ignition not observed")
        elif primed and quiet_start is None:
            quiet_start = point
        # Include the interval containing the first blast, even if it stalls.
        if active > 1 and chain_start is None:
            chain_start = previous
            report["first_secondary_s"] = elapsed
        if chain_start and (quiet_start is None or quiet_start == point):
            fps = rates(previous, point)[0]
            report["min_interval_fps"] = min(fps, report.get("min_interval_fps", fps))
        if quiet_start and ticks - quiet_start[2] >= 40:
            if chain_start is None:
                raise RuntimeError("no secondary TNT observed")
            report["quiet_s"] = quiet_start[0]
            report["chain_fps"], report["client_ticks_s"] = rates(chain_start, quiet_start)
            report["recovery_fps"] = rates(quiet_start, point)[0]
            return
        previous = point
        time.sleep(0.2)


class ClientExit(Exception):
    pass


def run(args, report):
    with tempfile.TemporaryDirectory(prefix="tnt-") as scratch:
        root = Path(scratch)
        sock = root / ("ctl" + bench.control_path().suffix)
        env = lab.game_env(HORIZON_HOME=root, HORIZON_LAUNCHER_HOME=root / "launcher",
                           XDG_CONFIG_HOME=root / "config", XDG_DATA_HOME=root / "data")
        command = [str(args.client.resolve()), "--resources", str(args.resources.resolve()),
                   "--game-dir", scratch, "--control-socket", str(sock),
                   "--world", "Chain", "--creative", "--seed", "42", "--no-pause",
                   "--weather", "clear", "--time", "6000", "--render-distance", "12"]
        if not args.windowed:
            command.append("--offscreen")
        (root / "options.txt").write_text(
            'simulationDistance:12\nenableVsync:false\nmaxFps:260\ninactivityFpsLimit:"minimized"\n'
        )
        with (args.out / "client.log").open("w") as log:
            proc = subprocess.Popen(command, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT)
            control = bench.Control(sock)
            try:
                def checked(line, timeout=10):
                    if proc.poll() is not None:
                        raise ClientExit(f"client exited ({proc.returncode}), see client.log")
                    return control(line, timeout=timeout)

                setup(checked, args.side)
                status = checked("status")
                report.update(renderer=status["renderer"], render_distance=status["render_distance"])
                with (args.out / "samples.csv").open("w", newline="") as stream:
                    measure(checked, args.side, args.timeout, stream, report)
            finally:
                if proc.poll() is None:
                    try:
                        control("quit", timeout=2)
                        proc.wait(timeout=5)
                    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired):
                        proc.kill()
                        proc.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--client", required=True, type=Path)
    parser.add_argument("--resources", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--windowed", action="store_true", help="include window presentation")
    parser.add_argument("--side", type=int, default=10)
    parser.add_argument("--timeout", type=int, default=60, help="seconds after ignition")
    args = parser.parse_args()
    if not 2 <= args.side <= 100 or args.timeout < 5:
        parser.error("use --side 2..100 and --timeout >= 5")
    if args.out.exists():
        parser.error("--out must be a new directory")
    args.out.mkdir(parents=True)
    report = dict(side=args.side, blocks=args.side**3, seed=42, offscreen=not args.windowed,
                  timeout_s=args.timeout, complete=False)
    try:
        with args.client.open("rb") as binary:
            report["client_sha256"] = hashlib.file_digest(binary, "sha256").hexdigest()
        run(args, report)
        report["complete"] = True
    except (OSError, RuntimeError, ValueError, ClientExit) as error:
        report["error"] = str(error)
    finally:
        text = json.dumps(report, indent=2)
        (args.out / "summary.json").write_text(text + "\n")
        print(text)
    return 0 if report["complete"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
