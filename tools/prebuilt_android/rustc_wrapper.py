#!/usr/bin/env python3
"""Cargo's RUSTC_WRAPPER for the phone's prebuilt game: compiles each host library for the phone's compiler too (see
__init__.py), then runs rustc as asked."""

import os
import subprocess
import sys
from pathlib import Path


def values(args: list[str], flag: str) -> list[str]:
    split = [args[i + 1] for i, arg in enumerate(args[:-1]) if arg == flag]
    return split + [arg[len(flag) + 1:] for arg in args if arg.startswith(flag + "=")]


def phone_args(args: list[str], host: str, out: Path, libraries: str) -> list[str]:
    """`args` for the phone's host: its own output folder, and the libraries already built into it. This computer's
    folders stay for their macros; rustc passes over a library for another target."""
    made: list[str] = []
    skip = False
    for i, arg in enumerate(args):
        if skip:
            skip = False
            continue
        following = args[i + 1] if i + 1 < len(args) else ""
        if arg == "--out-dir":
            made += [arg, str(out)]
            skip = True
        elif arg == "-C" and following.startswith(("linker", "incremental", "link-arg")):
            skip = True
        elif arg == "-L" and following.startswith("dependency="):
            made += [arg, following, arg, f"dependency={out}"]
            skip = True
        elif arg == "--extern" and "=" in following:
            name, _, path = following.partition("=")
            # A macro runs in the compiler of this computer, so it stays this computer's.
            made += [arg, following if path.endswith(".so") else f"{name}={out / Path(path).name}"]
            skip = True
        else:
            made.append(arg)
    return made + ["--target", host, "-C", "target-feature=-crt-static", "-C", "linker=rust-lld",
                   "-C", "linker-flavor=ld.lld", "-L", f"native={libraries}"]


def main() -> int:
    rustc, args = sys.argv[1], sys.argv[2:]
    kinds = values(args, "--crate-type")
    is_library = kinds and set(kinds) <= {"lib", "rlib", "proc-macro"}
    if is_library and values(args, "--out-dir") and not values(args, "--target"):
        out = Path(os.environ["HORIZON_PHONE_OUT"])
        made = phone_args(args, os.environ["HORIZON_PHONE_HOST"], out, os.environ["HORIZON_PHONE_LIBRARIES"])
        # First, as cargo goes on to the crates that use this one once the other compile writes its metadata. Cargo
        # reads this process's output for that compile's artifacts: this one says only what went wrong.
        phone = subprocess.run([rustc, *made], capture_output=True, text=True)
        # Not every build tool needs to build there; a macro mods do need is missed when it is stamped.
        if phone.returncode:
            sys.stderr.write(f"not built for the phone: {values(args, '--crate-name')}\n{phone.stderr}")
    return subprocess.call([rustc, *args])


if __name__ == "__main__":
    sys.exit(main())
