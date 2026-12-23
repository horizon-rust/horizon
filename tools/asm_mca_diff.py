#!/usr/bin/env python3
"""Advisory base-vs-head assembly diff and llvm-mca pipeline estimate.

    python3 tools/asm_mca_diff.py horizon-simd
    python3 tools/asm_mca_diff.py horizon-simd --base origin/main --format md
    python3 tools/asm_mca_diff.py horizon-simd --single --format json

Builds a crate's library assembly for the current tree and, unless `--single` is given, for a
detached worktree of `--base` (default: the merge-base with origin/main). Each build uses its own
temporary CARGO_TARGET_DIR, and llvm-mca runs only on the extracted innermost loops (or whole
functions of at most 250 instructions). Missing llvm-mca or a failed cross-target build is reported
as a note and skipped. The tool is advisory: it always exits 0 after a completed diff.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

DEFAULT_CPUS_X86 = ("skylake", "znver4")
DEFAULT_CPUS_ARM = ("cortex-a55", "apple-m1", "neoverse-v1")
ALL_CPUS = DEFAULT_CPUS_X86 + DEFAULT_CPUS_ARM
RUST_HASH = re.compile(r"::h[0-9a-f]{16}$")
LABEL = re.compile(r"^([.$A-Za-z_][\w.$@]*):\s*$")
LOCAL_LABEL = re.compile(r"[.$A-Za-z_][\w.$@]*")
ARM_BRANCH = re.compile(r"^(?:b(?:\.[a-z]+)?|cb?n?[zb]|tbz|tbnz)$")
FMA = ("vfmadd", "vfmsub", "vfnmadd", "vfnmsub", "fmadd", "fmsub", "fnmadd", "fnmsub")
CALLS = ("call", "callq", "bl", "blr", "blx")
VECTOR_WIDTHS = ("zmm", "ymm", "xmm", "neon")


@dataclass
class Instruction:
    mnemonic: str
    operands: str
    line: str


@dataclass
class SymbolAsm:
    name: str
    items: list[tuple[str, object]] = field(default_factory=list)

    @property
    def instructions(self) -> list[Instruction]:
        return [value for kind, value in self.items if kind == "insn"]


@dataclass
class Loop:
    label: str
    instructions: list[Instruction] = field(default_factory=list)


def _strip_comment(line: str) -> str:
    line = line.split("//", 1)[0].rstrip()
    return "" if line.lstrip().startswith("#") else line


def parse_asm(text: str) -> dict[str, SymbolAsm]:
    """Split GNU assembly into its top-level labels and their instructions."""
    symbols: dict[str, SymbolAsm] = {}
    current: SymbolAsm | None = None
    for raw in text.splitlines():
        line = _strip_comment(raw).strip()
        if not line:
            continue
        label = LABEL.match(line)
        if label:
            name = label[1]
            if not name.startswith("."):
                current = symbols.setdefault(name, SymbolAsm(name))
            elif current is not None and name.startswith(".L"):
                current.items.append(("label", name))
            continue
        if line.startswith(".") or current is None:
            continue
        parts = line.split(None, 1)
        current.items.append(("insn", Instruction(parts[0].lower(),
                                                  parts[1].strip() if len(parts) > 1 else "", line)))
    return symbols


def strip_rust_hash(name: str) -> str:
    return RUST_HASH.sub("", name.strip())


def canonical_name(raw: str, demangled: str | None = None) -> str:
    return strip_rust_hash(demangled if demangled is not None else raw)


class Demangler:
    """Resolve raw symbol names through llvm-cxxfilt when it is installed."""

    def __init__(self, tool: str | None = None):
        self.tool = shutil.which("llvm-cxxfilt") if tool is None else tool

    def map(self, names: list[str]) -> dict[str, str]:
        unique = list(dict.fromkeys(name for name in names if name))
        identity = {name: name for name in unique}
        if not self.tool or not unique:
            return identity
        try:
            result = subprocess.run([self.tool], input="\n".join(unique) + "\n",
                                    capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.TimeoutExpired):
            return identity
        lines = result.stdout.splitlines()
        return dict(zip(unique, lines)) if not result.returncode and len(lines) == len(unique) else identity


def _is_branch(mnemonic: str) -> bool:
    if mnemonic.startswith("j"):
        return True
    return bool(ARM_BRANCH.match(mnemonic)) and mnemonic not in ("bl", "blr", "blx")


def extract_loops(items: list[tuple[str, object]]) -> list[Loop]:
    """Innermost back-edge loops with at least four instructions."""
    labels: dict[str, int] = {}
    instruction_at: list[Instruction | None] = []
    for kind, value in items:
        if kind == "label":
            labels[value] = len(instruction_at)
        else:
            instruction_at.append(value)
    candidates: list[tuple[str, int, int, list[Instruction]]] = []
    for end, instruction in enumerate(instruction_at):
        if instruction is None or not _is_branch(instruction.mnemonic):
            continue
        tokens = LOCAL_LABEL.findall(instruction.operands)
        target = next((token for token in reversed(tokens) if token in labels), None)
        if target is None or labels[target] >= end:
            continue
        body = [inst for inst in instruction_at[labels[target]:end + 1] if inst is not None]
        if len(body) >= 4:
            candidates.append((target, labels[target], end, body))
    inner = [candidate for candidate in candidates
             if not any(other is not candidate and candidate[1] <= other[1] and other[2] <= candidate[2]
                        for other in candidates)]
    return [Loop(label, body) for label, _start, _end, body in sorted(inner, key=lambda c: (c[1], c[2]))]


def _callee_name(operands: str) -> str | None:
    token = operands.strip().lstrip("*").split(",", 1)[0].strip().split()[0] if operands.strip() else ""
    token = token.removesuffix("@PLT").strip("\"'")
    if not token or token.startswith("%") or re.fullmatch(r"(?:[re]?[abcd]x|w\d+|x\d+|r\d+|sp)", token):
        return None
    return token


def structural_metrics(instructions: list[Instruction], loops: list[Loop] | None = None,
                       callee=canonical_name) -> dict:
    vectors = {width: 0 for width in VECTOR_WIDTHS}
    traps = {"vzeroupper": 0, "vzeroupper_in_loop": 0, "vmaskmov": 0, "vgather": 0,
             "fma": 0, "popcnt_lzcnt": 0}
    callees: list[str] = []
    stack_frame = stack_slot_ops = calls = 0
    for instruction in instructions:
        mnemonic, operands = instruction.mnemonic, instruction.operands
        low = operands.lower()
        if "zmm" in low:
            vectors["zmm"] += 1
        elif "ymm" in low:
            vectors["ymm"] += 1
        elif "xmm" in low:
            vectors["xmm"] += 1
        elif re.search(r"\b[qv]\d+\b", low):
            vectors["neon"] += 1
        if mnemonic.startswith(("sub", "add")) and re.search(r"(?:%rsp| sp)\b", operands):
            match = re.search(r"\$?(-?\d+)", operands)
            if mnemonic.startswith("sub") and match and int(match[1]) > 0:
                stack_frame += int(match[1])
            elif mnemonic.startswith("sub"):
                stack_frame = max(stack_frame, 0)
        match = re.search(r"\[sp,\s*#-(\d+)\]", operands)
        if match:
            stack_frame += int(match[1])
        if "%rsp" in low or "[sp" in low:
            sp_adjust = mnemonic.startswith(("sub", "add")) and re.search(r"%rsp\s*$", operands) is not None
            arm_adjust = re.search(r"\[sp,\s*#-?\d+\]!|\[sp\],\s*#\d+", operands) is not None
            if not sp_adjust and not arm_adjust:
                stack_slot_ops += 1
        if mnemonic in CALLS:
            calls += 1
            name = _callee_name(operands)
            if name:
                callees.append(callee(name))
        if mnemonic == "vzeroupper":
            traps["vzeroupper"] += 1
        if mnemonic.startswith("vmaskmov"):
            traps["vmaskmov"] += 1
        if mnemonic.startswith("vgather"):
            traps["vgather"] += 1
        if mnemonic.startswith(FMA):
            traps["fma"] += 1
        if mnemonic.startswith(("popcnt", "lzcnt")):
            traps["popcnt_lzcnt"] += 1
    for loop in loops or []:
        traps["vzeroupper_in_loop"] += sum(inst.mnemonic == "vzeroupper" for inst in loop.instructions)
    return {"instructions": len(instructions), "vectors": vectors, "stack_frame": stack_frame,
            "stack_slot_ops": stack_slot_ops, "calls": calls,
            "callees": sorted(set(callees)), "traps": traps}


def parse_mca_json(payload: str, instructions: int, iterations: int) -> dict | None:
    try:
        data = json.loads(payload)
    except (TypeError, ValueError):
        return None
    summary = data.get("SummaryView") if isinstance(data, dict) else None
    if not isinstance(summary, dict):
        return None

    def number(*keys):
        for key in keys:
            value = summary.get(key, data.get(key))
            if isinstance(value, (int, float)):
                return float(value)
        return None

    throughput = number("BlockRThroughput", "Block RThroughput")
    ipc = number("IPC")
    uops_cycle = number("uOps Per Cycle", "uOpsPerCycle")
    total_cycles = number("TotalCycles", "Total Cycles")
    uops_iteration = round(uops_cycle / ipc * instructions, 2) if uops_cycle is not None and ipc else None
    return {"block_rthroughput": throughput, "ipc": ipc, "uops_per_iteration": uops_iteration,
            "total_cycles": total_cycles, "instructions": instructions, "iterations": iterations}


def run_mca(instructions: list[Instruction], cpu: str, iterations: int = 100,
            exe: str | None = None) -> dict | None:
    executable = shutil.which("llvm-mca") if exe is None else exe
    if not executable:
        return None
    text = "\n".join(inst.line for inst in instructions) + "\n"
    try:
        result = subprocess.run([executable, f"-mcpu={cpu}", f"-iterations={iterations}", "--json", "-"],
                                input=text, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return parse_mca_json(result.stdout, len(instructions), iterations) if result.returncode == 0 else None


def cpus_for_target(triple: str, cpus: list[str] | tuple[str, ...] = ALL_CPUS) -> list[str]:
    lowered = triple.lower()
    default = list(cpus) == list(ALL_CPUS)
    if lowered.startswith(("x86_64", "i686", "i586")):
        wanted = DEFAULT_CPUS_X86
    elif lowered.startswith(("aarch64", "arm")):
        wanted = DEFAULT_CPUS_ARM
    else:
        return list(ALL_CPUS) if default else [cpu for cpu in cpus if cpu in ALL_CPUS]
    return list(wanted) if default else [cpu for cpu in cpus if cpu in wanted]


def analyze_assembly(text: str, demangler=None, cpus: list[str] | tuple[str, ...] = (),
                     mca_iterations: int = 100, mca_exe: str | None = None) -> dict[str, dict]:
    symbols = parse_asm(text)
    raw_names = list(symbols)
    for symbol in symbols.values():
        for instruction in symbol.instructions:
            name = _callee_name(instruction.operands) if instruction.mnemonic in CALLS else None
            if name:
                raw_names.append(name)
    mapping = demangler.map(raw_names) if demangler is not None else {name: name for name in raw_names}

    def resolve(name: str) -> str:
        return canonical_name(name, mapping.get(name, name))

    reports: dict[str, dict] = {}
    for raw, symbol in symbols.items():
        loops = extract_loops(symbol.items)
        metrics = structural_metrics(symbol.instructions, loops, callee=resolve)
        mca: dict[str, dict] = {}
        if cpus:
            samples = [(f"loop {loop.label}", loop.instructions) for loop in loops]
            if not samples and len(symbol.instructions) <= 250:
                samples = [("function", symbol.instructions)]
            for label, body in samples:
                for cpu in cpus:
                    measured = run_mca(body, cpu, mca_iterations, mca_exe)
                    if measured is not None:
                        measured.update({"loop": label, "cpu": cpu})
                        mca[f"{label}@{cpu}"] = measured
        reports[resolve(raw)] = {"metrics": metrics, "loops": [
            {"label": loop.label, "instructions": len(loop.instructions)} for loop in loops], "mca": mca}
    return reports


def callee_flags(name: str) -> list[str]:
    lowered = name.lower()
    flags = []
    if "panic" in lowered or "slice_index_fail" in lowered:
        flags.append("panic")
    if any(token in lowered for token in ("alloc", "rawvec", "do_reserve", "__rust_alloc")):
        flags.append("alloc")
    if name.startswith("horizon_simd::") or "::horizon_simd::" in name:
        flags.append("uninlined_horizon_simd")
    return flags


def _metric_delta(before: dict, after: dict) -> dict:
    delta = {key: after[key] - before[key] for key in ("instructions", "stack_frame", "stack_slot_ops", "calls")}
    delta["vectors"] = {key: after["vectors"][key] - before["vectors"][key] for key in VECTOR_WIDTHS}
    delta["traps"] = {key: after["traps"][key] - before["traps"][key] for key in before["traps"]}
    return delta


def diff_reports(base: dict[str, dict], head: dict[str, dict]) -> list[dict]:
    rows: list[dict] = []
    for name in sorted(set(base) | set(head)):
        before, after = base.get(name), head.get(name)
        if before is None:
            rows.append({"symbol": name, "status": "added", "metrics": after["metrics"]})
        elif after is None:
            rows.append({"symbol": name, "status": "removed", "metrics": before["metrics"]})
        else:
            delta = _metric_delta(before["metrics"], after["metrics"])
            added = sorted(set(after["metrics"]["callees"]) - set(before["metrics"]["callees"]))
            removed = sorted(set(before["metrics"]["callees"]) - set(after["metrics"]["callees"]))
            flags = {callee: callee_flags(callee) for callee in added if callee_flags(callee)}
            nonzero = any(delta[key] for key in ("instructions", "stack_frame", "stack_slot_ops", "calls"))
            nonzero |= any(delta["vectors"].values()) or any(delta["traps"].values())
            mca_changed = before.get("mca", {}) != after.get("mca", {})
            if nonzero or added or removed or mca_changed:
                rows.append({"symbol": name, "status": "changed", "delta": delta,
                             "added_callees": added, "removed_callees": removed, "flags": flags,
                             "mca": after.get("mca", {})})
    return rows


def _flatten_mca(rows: list[dict]) -> list[dict]:
    entries = []
    for row in rows:
        for measured in (row.get("mca") or {}).values():
            entries.append({"symbol": row["symbol"], **measured})
    return entries


def render_json(report: dict) -> str:
    return json.dumps(report, indent=2) + "\n"


def render_text(report: dict) -> str:
    lines = [f"asm_mca_diff crate={report['crate']} base={report.get('base') or 'single'} heads={len(report.get('targets', {}))}"]
    lines += [f"note: {note}" for note in report.get("notes", [])]
    for row in report.get("symbols", []):
        if row["status"] == "single":
            metrics = row["metrics"]
            vectors = ", ".join(f"{key}={value}" for key, value in metrics["vectors"].items() if value)
            lines.append(f"single: {row['symbol']} insns={metrics['instructions']} frame={metrics['stack_frame']} "
                         f"slots={metrics['stack_slot_ops']} calls={metrics['calls']}"
                         + (f" vectors=({vectors})" if vectors else ""))
            continue
        if row["status"] != "changed":
            lines.append(f"{row['status']}: {row['symbol']}")
            continue
        delta = row["delta"]
        vectors = ", ".join(f"{key}{value:+d}" for key, value in delta["vectors"].items() if value)
        traps = ", ".join(f"{key}{value:+d}" for key, value in delta["traps"].items() if value)
        lines.append(f"changed: {row['symbol']} insns{delta['instructions']:+d} "
                     f"frame{delta['stack_frame']:+d} slots{delta['stack_slot_ops']:+d} calls{delta['calls']:+d}")
        if vectors:
            lines.append(f"  vectors: {vectors}")
        if traps:
            lines.append(f"  traps: {traps}")
        if row["added_callees"]:
            lines.append("  added callees: " + ", ".join(row["added_callees"]))
            for callee, flags in row["flags"].items():
                lines.append(f"    {callee}: {', '.join(flags)}")
        if row["removed_callees"]:
            lines.append("  removed callees: " + ", ".join(row["removed_callees"]))
    mca = _flatten_mca(report.get("symbols", []))
    if mca:
        lines.append("llvm-mca:")
        for entry in mca:
            lines.append(f"  {entry['symbol']} {entry['loop']} {entry['cpu']}: "
                         f"rthroughput={entry['block_rthroughput']} ipc={entry['ipc']} "
                         f"uops/iter={entry['uops_per_iteration']} cycles={entry['total_cycles']}")
    return "\n".join(lines) + "\n"


def render_md(report: dict) -> str:
    lines = ["## asm_mca_diff", "", f"Crate: `{report['crate']}`, base: `{report.get('base') or 'single'}`", ""]
    for note in report.get("notes", []):
        lines.append(f"- Note: {note}")
    if report.get("notes"):
        lines.append("")
    rows = report.get("symbols", [])
    lines += ["| Symbol | Status | Δ insns | Δ frame | Δ slots | Δ calls |", "|---|---|---:|---:|---:|---:|"]
    for row in rows:
        if row["status"] == "changed":
            delta = row["delta"]
            lines.append(f"| `{row['symbol']}` | changed | {delta['instructions']:+d} | {delta['stack_frame']:+d} | "
                         f"{delta['stack_slot_ops']:+d} | {delta['calls']:+d} |")
        else:
            lines.append(f"| `{row['symbol']}` | {row['status']} | | | | |")
    mca = _flatten_mca(rows)
    if mca:
        lines += ["", "| Symbol / Loop | Target CPU | BlockRThroughput | IPC | uOps/iter | TotalCycles |",
                  "|---|---|---:|---:|---:|---:|"]
        for entry in mca:
            lines.append(f"| `{entry['symbol']}` ({entry['loop']}) | `{entry['cpu']}` | "
                         f"{entry['block_rthroughput']} | {entry['ipc']} | "
                         f"{entry['uops_per_iteration']} | {entry['total_cycles']} |")
    return "\n".join(lines) + "\n"


def render_report(report: dict, fmt: str) -> str:
    return {"json": render_json, "md": render_md, "text": render_text}[fmt](report)


def _run(command: list[str], cwd: Path, env: dict | None = None, check: bool = True):
    return subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, check=check, timeout=600)


def host_triple() -> str:
    try:
        output = _run(["rustc", "-vV"], Path.cwd(), check=False).stdout
        match = re.search(r"^host:\s*(\S+)", output, re.MULTILINE)
        if match:
            return match[1]
    except OSError:
        pass
    machine = platform.machine().lower()
    return {"amd64": "x86_64-unknown-linux-gnu", "arm64": "aarch64-apple-darwin"}.get(
        machine, f"{machine}-unknown-unknown")


def resolve_base(root: Path, base_ref: str | None) -> str:
    if base_ref:
        return _run(["git", "rev-parse", base_ref], root).stdout.strip()
    return _run(["git", "merge-base", "HEAD", "origin/main"], root).stdout.strip()


def emit_asm(root: Path, crate: str, triple: str, target_dir: Path) -> tuple[str | None, str]:
    env = dict(os.environ, CARGO_INCREMENTAL="0", CARGO_TARGET_DIR=str(target_dir))
    command = ["cargo", "rustc", "--locked", "--profile", "fast", "-p", crate, "--lib",
               "--target", triple, "--", "--emit=asm", "-C", "codegen-units=1"]
    try:
        result = _run(command, root, env=env, check=False)
    except OSError as error:
        return None, f"cannot run cargo: {error}"
    if result.returncode != 0:
        tail = (result.stderr.strip().splitlines() or ["cargo rustc failed"])[-1]
        return None, tail
    files = sorted(target_dir.rglob("*.s"))
    if not files:
        return None, "cargo wrote no .s file"
    return "\n".join(path.read_text(encoding="utf-8", errors="replace") for path in files), ""


def build_report(crate: str, root: Path, base_sha: str | None, targets: list[str], cpus: list[str],
                 single: bool, iterations: int) -> dict:
    notes: list[str] = []
    demangler = Demangler()
    report = {"crate": crate, "base": None if single else base_sha, "targets": {}, "notes": notes,
              "symbols": []}
    worktree = None
    with tempfile.TemporaryDirectory(prefix="asm-mca-diff-") as temporary:
        work = Path(temporary)
        try:
            if not single:
                worktree = work / "base"
                _run(["git", "worktree", "add", "--detach", str(worktree), base_sha], root)
            heads: dict[str, dict] = {}
            bases: dict[str, dict] = {}
            for triple in targets:
                target_cpus = cpus_for_target(triple, cpus)
                head_text, error = emit_asm(root, crate, triple, work / f"head-{triple}")
                if head_text is None:
                    notes.append(f"skipped head {triple}: {error}")
                else:
                    heads[triple] = analyze_assembly(head_text, demangler, target_cpus, iterations)
                if not single:
                    base_text, error = emit_asm(worktree, crate, triple, work / f"base-{triple}")
                    if base_text is None:
                        notes.append(f"skipped base {triple}: {error}")
                    else:
                        bases[triple] = analyze_assembly(base_text, demangler, target_cpus, iterations)
                if triple in heads or triple in bases:
                    report["targets"][triple] = {
                        "head_symbols": sorted(heads.get(triple, {})),
                        "base_symbols": sorted(bases.get(triple, {})),
                    }
                    if single:
                        for name, entry in heads.get(triple, {}).items():
                            report["symbols"].append({"symbol": name, "status": "single",
                                                      "metrics": entry["metrics"], "mca": entry.get("mca", {})})
                    else:
                        rows = diff_reports(bases.get(triple, {}), heads.get(triple, {}))
                        for row in rows:
                            row["target"] = triple
                        report["symbols"].extend(rows)
            if not report["targets"]:
                notes.append("no target produced assembly")
        finally:
            if worktree is not None:
                try:
                    _run(["git", "worktree", "remove", "--force", str(worktree)], root, check=False)
                except OSError:
                    pass
    return report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("crate", help="workspace crate to inspect, e.g. horizon-simd")
    parser.add_argument("--base", help="git ref to compare against (default: merge-base with origin/main)")
    parser.add_argument("--single", action="store_true", help="analyze only the current tree")
    parser.add_argument("--format", choices=("text", "md", "json"), default="text")
    parser.add_argument("--target", action="append", dest="targets",
                        help="target triple (repeatable; default: host and aarch64-unknown-linux-gnu)")
    parser.add_argument("--cpu", action="append", dest="cpus", help="llvm-mca CPU (repeatable)")
    parser.add_argument("--mca-iterations", type=int, default=100)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args(argv)
    root = args.root.resolve()
    targets = args.targets or [host_triple()]
    if not args.targets and targets[0].startswith("x86_64") and "aarch64-unknown-linux-gnu" not in targets:
        targets.append("aarch64-unknown-linux-gnu")
    cpus = args.cpus or list(ALL_CPUS)
    try:
        base_sha = None if args.single else resolve_base(root, args.base)
    except (OSError, subprocess.CalledProcessError) as error:
        base_sha = None
        if not args.single:
            print(f"asm_mca_diff: cannot resolve base ref ({error})", file=sys.stderr)
            return 0
    report = build_report(args.crate, root, base_sha, targets, cpus, args.single, args.mca_iterations)
    sys.stdout.write(render_report(report, args.format))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
