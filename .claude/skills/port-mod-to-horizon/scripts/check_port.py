#!/usr/bin/env python3
"""Check that a port's claims in PORT.md are backed by evidence, tests and credits.

Usage: python check_port.py <project> [--release]
Exit codes: 0 fine, 1 problems found, 2 cannot check.
"""
import argparse
import pathlib
import re
import sys
import tomllib

EVIDENCE = ("observed:", "data:", "docs:", "author:", "vanilla:", "assumed:")
STATUS = ("todo", "coded", "done", "adapted", "blocked", "dropped")
COLUMNS = ["id", "behaviour", "evidence", "horizon home", "proof", "status"]
SKIP = {"target", ".horizon", ".git", "node_modules"}
TEST = re.compile(r"#\[test\]\s*(?:#\[[^\]]*\]\s*)*(?:pub\s+)?fn\s+(\w+)")


def files(root):
    for path in root.iterdir():
        if path.name in SKIP or path.is_symlink():
            continue
        if path.is_dir():
            yield from files(path)
        else:
            yield path


def read(path):
    return path.read_text(encoding="utf-8", errors="replace")


def cells(line):
    return [c.strip().replace("\\|", "|") for c in re.split(r"(?<!\\)\|", line.strip())[1:-1]]


def behaviour_rows(text):
    section = re.search(r"^## Behaviour\s*$(.*?)(?=^## |\Z)", text, re.M | re.S)
    table = [cells(x) for x in section[1].splitlines() if x.strip().startswith("|")] if section else []
    if len(table) < 2 or [c.lower() for c in table[0]] != COLUMNS:
        return None
    return table[2:]


def check_row(row, tests, errors):
    if len(row) != len(COLUMNS):
        errors.append(f"row {row[0] if row else '?'}: {len(row)} cells, not {len(COLUMNS)} (write | as \\|)")
        return None
    rid, what, evidence, home, proof, status = row
    evidence, status = evidence.replace("`", ""), status.strip("`").lower()
    if not what:
        errors.append(f"{rid}: no behaviour described")
    tag = next((t for t in EVIDENCE if evidence.startswith(t)), None)
    if not tag or not evidence[len(tag):].strip():
        errors.append(f"{rid}: evidence must start with one of {' '.join(EVIDENCE)} and say where it comes from")
    if status not in STATUS:
        errors.append(f"{rid}: unknown status '{status}'; use {', '.join(STATUS)}")
    if status == "done" and tag == "assumed:":
        errors.append(f"{rid}: an assumed behaviour can't be 'done'; find evidence or mark it 'adapted'")
    if status in ("coded", "done", "adapted"):
        if not home:
            errors.append(f"{rid}: say where it lives in the port")
        named = re.findall(r"(?:rule|host):(\w+)", proof)
        if status == "done" and not re.search(r"(?:host|played):\w+", proof):
            errors.append(f"{rid}: 'done' needs proof that reaches the game: host:test_name or played:BUILD ...; "
                          "until then it is 'coded'")
        errors += [f"{rid}: no #[test] function named {name} in the source" for name in named if name not in tests]
    return rid, status, tag, "played:" in proof


def check_release(root, checked, errors):
    top = {p.name.upper(): p for p in root.iterdir() if p.is_file()}
    for wanted in ("LICENSE", "NOTICE", "README"):
        if not any(name.startswith(wanted) for name in top):
            errors.append(f"missing {wanted}")
    readme = next((p for name, p in sorted(top.items()) if name.startswith("README")), None)
    heading = r"^#+ Differences from the original\s*$(.*?)(?=^#+ |\Z)"
    section = re.search(heading, read(readme), re.M | re.S | re.I) if readme else None
    for rid, status, *_ in checked:
        if status == "todo":
            errors.append(f"{rid}: still 'todo'")
        elif status != "done" and not (section and re.search(rf"\b{re.escape(rid)}\b", section[1])):
            errors.append(f"{rid}: '{status}' but not under 'Differences from the original' in the README")
    for path in (root / "NOTICE", root / "PORT.md"):
        if path.is_file() and re.search(r"<(?!https?://)[a-z0-9][^>\n]*>", read(path), re.I):
            errors.append(f"{path.name}: still has a <placeholder>")


def main():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("project", type=pathlib.Path)
    ap.add_argument("--release", action="store_true", help="also require everything a published port needs")
    args = ap.parse_args()
    root = args.project
    try:
        rows = behaviour_rows((root / "PORT.md").read_text(encoding="utf-8"))
        manifest = tomllib.loads((root / "horizon-mod.toml").read_text(encoding="utf-8"))
    except (OSError, ValueError) as err:
        print(f"cannot check: {err}", file=sys.stderr)
        return 2
    if rows is None:
        print(f"cannot check: PORT.md needs '## Behaviour' with a table: {' | '.join(COLUMNS)}", file=sys.stderr)
        return 2

    errors, tests = [], set()
    for path in files(root):
        if path.suffix == ".rs":
            tests.update(TEST.findall(read(path)))
        elif path.suffix in (".class", ".java", ".kt"):
            errors.append(f"{path.relative_to(root)}: Java code doesn't belong in a port")

    checked = [r for r in (check_row(row, tests, errors) for row in rows) if r]
    ids = [r[0] for r in checked]
    errors += [f"{rid}: used by more than one row" for rid in sorted({i for i in ids if ids.count(i) > 1})]
    if not rows:
        errors.append("the behaviour table is empty")
    origin = manifest.get("ported_from")
    missing = [k for k in ("id", "version", "license", "url") if not (isinstance(origin, dict) and origin.get(k))]
    if missing:
        errors.append(f"horizon-mod.toml: ported_from lacks {', '.join(missing)}")
    if args.release:
        check_release(root, checked, errors)

    count = {s: sum(r[1] == s for r in checked) for s in STATUS}
    print("behaviours: " + ", ".join(f"{n} {s}" for s, n in count.items() if n))
    guesses = [r[0] for r in checked if r[2] == "assumed:"]
    if guesses:
        print(f"assumed, still worth checking in the Java game: {', '.join(guesses)}")
    unplayed = [r[0] for r in checked if r[1] in ("coded", "done", "adapted") and not r[3]]
    if unplayed:
        print(f"never played in Horizon: {', '.join(unplayed)}")
    for error in errors:
        print(f"error: {error}")
    print("OK" if not errors else f"{len(errors)} problem(s)")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
