#!/usr/bin/env python3
"""Describe a Java mod jar for a port: metadata, licence, dependencies and file census.

Never opens .class, .java or .kt entries; it only counts them.
Usage: python inventory.py mod.jar [--json]
Exit codes: 0 read, 2 unreadable input.
"""
import argparse
import collections
import json
import re
import sys
import tomllib
import zipfile

# Metadata is small text. A bigger entry is broken or hostile, so it isn't loaded.
MAX_TEXT = 2 * 1024 * 1024
CODE = (".class", ".java", ".kt", ".scala", ".groovy")
PLATFORM = {"minecraft", "java", "fabricloader", "fabric-loader", "forge", "neoforge", "quilt_loader"}


def parse(jar, name, loader, notes):
    info = jar.getinfo(name)
    if info.file_size > MAX_TEXT:
        notes.append(f"{name} skipped: larger than {MAX_TEXT} bytes")
        return {}
    try:
        data = loader(jar.read(info).decode("utf-8-sig", "replace"))
    except ValueError as err:  # JSON and TOML errors are both ValueErrors
        notes.append(f"{name} could not be parsed: {err}")
        return {}
    return data if isinstance(data, dict) else {}


def lenient_json(raw):
    return json.loads(raw, strict=False)  # some mods put raw line breaks in descriptions


def as_list(value):
    return value if isinstance(value, list) else [value] if value else []


def as_dict(value):
    return value if isinstance(value, dict) else {}


def people(value):
    if isinstance(value, dict):
        return list(value)
    return [p.get("name", "?") if isinstance(p, dict) else str(p) for p in as_list(value)]


def from_fabric(meta):
    return {
        "loader": "fabric", "id": meta.get("id"), "name": meta.get("name"), "version": meta.get("version"),
        "license": meta.get("license"), "authors": people(meta.get("authors")), "links": as_dict(meta.get("contact")),
        "side": meta.get("environment", "*"), "requires": list(as_dict(meta.get("depends"))),
        "optional": [*as_dict(meta.get("recommends")), *as_dict(meta.get("suggests"))],
    }


def from_quilt(meta):
    quilt = as_dict(meta.get("quilt_loader"))
    info = as_dict(quilt.get("metadata"))
    return {
        "loader": "quilt", "id": quilt.get("id"), "name": info.get("name"), "version": quilt.get("version"),
        "license": info.get("license"), "authors": people(info.get("contributors")),
        "links": as_dict(info.get("contact")), "side": "*", "optional": [],
        "requires": [d.get("id") if isinstance(d, dict) else d for d in as_list(quilt.get("depends"))],
    }


def from_toml(meta, loader):
    for mod in as_list(meta.get("mods")):
        deps = as_list(as_dict(meta.get("dependencies")).get(mod.get("modId")))
        deps = [d for d in deps if isinstance(d, dict)]
        # Forge says mandatory = true; NeoForge says type = "required", which is also the default.
        needed = [d.get("modId") for d in deps if d.get("mandatory", d.get("type", "required") == "required")]
        yield {
            "loader": loader, "id": mod.get("modId"), "name": mod.get("displayName"), "version": mod.get("version"),
            "license": meta.get("license"), "authors": people(mod.get("authors") or meta.get("authors")),
            "links": {"home": mod.get("displayURL"), "issues": meta.get("issueTrackerURL")}, "side": "*",
            "requires": needed, "optional": [d.get("modId") for d in deps if d.get("modId") not in needed],
        }


def inventory(path):
    notes, mods = [], []
    with zipfile.ZipFile(path) as jar:
        names = [n for n in jar.namelist() if not n.endswith("/")]
        present = set(names)
        if "fabric.mod.json" in present:
            mods.append(from_fabric(parse(jar, "fabric.mod.json", lenient_json, notes)))
        if "quilt.mod.json" in present:
            mods.append(from_quilt(parse(jar, "quilt.mod.json", lenient_json, notes)))
        for name, loader in (("META-INF/neoforge.mods.toml", "neoforge"), ("META-INF/mods.toml", "forge")):
            if name in present:
                mods += from_toml(parse(jar, name, tomllib.loads, notes), loader)

        mixins = {}
        for name in names:
            if re.fullmatch(r"[^/]*mixins?[^/]*\.json", name) and "refmap" not in name:
                meta = parse(jar, name, lenient_json, notes)
                mixins[name] = sum(len(as_list(meta.get(k))) for k in ("mixins", "client", "server"))

        content = collections.Counter()
        for name in names:
            part = name.split("/")
            if part[0] in ("assets", "data") and len(part) > 3:
                content[f"{part[0]}/*/{part[2]}"] += 1
        if not mods:
            notes.append("no mod metadata found: a plain library, a plugin, or not a mod")
        legal = re.compile(r"(licen[cs]e|notice|copying|credits)", re.I)
        access = (".accesswidener", ".classtweaker", "accesstransformer.cfg")
        return {
            "file": str(path), "mods": mods, "notes": notes, "mixins": mixins,
            "code_files": sum(n.endswith(CODE) for n in names), "content": dict(content.most_common()),
            "bundled_jars": [n for n in names if n.endswith(".jar")],
            "legal_files": [n for n in names if legal.search(n.split("/")[-1]) and not n.endswith(CODE)],
            "access_changes": [n for n in names if n.endswith(access)],
        }


def show(report):
    for mod in report["mods"]:
        print(f"{mod['name'] or mod['id']} ({mod['id']}) {mod['version']}, {mod['loader']}, side {mod['side']}")
        print(f"  licence:  {mod['license'] or 'NOT STATED: find it before anything else'}")
        print(f"  authors:  {', '.join(map(str, mod['authors'])) or 'not stated'}")
        print(f"  links:    {', '.join(str(v) for v in mod['links'].values() if v) or 'none'}")
        for key in ("requires", "optional"):
            libs = sorted({str(d) for d in mod[key] if d and d not in PLATFORM})
            print(f"  {key}: {', '.join(libs) or 'nothing beyond the loader'}")
    print(f"code files: {report['code_files']} (not opened)")
    print(f"mixins declared: {sum(report['mixins'].values())} in {len(report['mixins'])} config(s)")
    for key in ("access_changes", "bundled_jars", "legal_files"):
        print(f"{key.replace('_', ' ')}: {', '.join(report[key]) or 'none'}")
    print("content files:")
    for kind, count in report["content"].items():
        print(f"  {count:6} {kind}")
    for note in report["notes"]:
        print(f"note: {note}")


def main():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to cp1252
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("jar")
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args()
    try:
        report = inventory(args.jar)
    except (OSError, zipfile.BadZipFile, RuntimeError) as err:
        print(f"error: cannot read {args.jar}: {err}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(report, indent=2, ensure_ascii=False, default=str))
    else:
        show(report)
    return 0


if __name__ == "__main__":
    sys.exit(main())
