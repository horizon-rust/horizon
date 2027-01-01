#!/usr/bin/env python3
"""Compare actual game dispatch in two local Linux server SDKs built with the same settings.

python3 tools/fn_replace/bench.py BEFORE AFTER [--rounds 9] [--millions 100]
Each SDK is the output of tools/prebuilt_game.py build --server.
"""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from prebuilt_game import dylib, extern_args


def compile_bench(sdk, program):
    deps = sdk / "deps"
    identity = json.loads((sdk / "horizon-prebuilt.json").read_text())
    std = subprocess.check_output(["rustc", "--print", "target-libdir"], text=True).strip()
    subprocess.run(["rustc", "--edition=2024", "-Cprefer-dynamic", "-O",
                    "-L", f"dependency={deps}", "-L", f"dependency={sdk / 'host'}",
                    "-L", f"native={sdk / 'native'}", *extern_args(deps, "horizon_client"),
                    "--extern", f"horizon_mod_host={dylib(deps, 'horizon_mod_host')}",
                    *(f"-Clink-arg={arg}" for arg in identity["link_args"]),
                    "-o", program, Path(__file__).with_suffix(".rs")], check=True)
    return dict(os.environ, LD_LIBRARY_PATH=f"{deps}:{std}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--rounds", type=int, default=9)
    parser.add_argument("--millions", type=int, default=100)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as scratch:
        games = {name: compile_bench(getattr(args, name).resolve(), Path(scratch) / name)
                 for name in ["before", "after"]}
        times = {(name, mode): [] for mode in ["idle", "patched"] for name in games}
        for i in range(args.rounds):
            # Alternate order to balance frequency ramp-up.
            for name, mode in (times if i % 2 == 0 else reversed(times)):
                line = subprocess.check_output([Path(scratch) / name, mode, str(args.millions)],
                                               env=games[name], cwd=scratch, text=True)
                times[name, mode].append(float(line.split()[1]))
        for (name, mode), samples in times.items():
            print(f"{name} {mode}: median {statistics.median(samples):.3f} ns/call, samples {samples}")


if __name__ == "__main__":
    main()
