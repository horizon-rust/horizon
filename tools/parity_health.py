#!/usr/bin/env python3
"""Parity health: one fast, honest view of the vanilla-parity state.

The project's goal is byte-for-byte parity with vanilla Minecraft in Rust, and
the work is tracked in two places: the parity harnesses that prove a feature
matches, and the ignored-test policy rows that list the tests which do not yet
run (or are too slow / need special environments). The latter is large and
flat: one file per topic, thousands of rows. There is no aggregate view of
"how much is done, what is being skipped and why, and where the biggest
clusters of unfinished work are".

This tool reads both with no Rust build — no oracle, no JaCoCo, no JDK — and
prints a single dashboard:

- **Harness inventory**: how many parity harnesses (`tools/test_*_parity.py`)
  and corpus scripts (`tools/*_corpus.py`) exist, and the topics they cover.
- **Ignored-row composition**: the total ignored-test rows, broken down by
  mark (`daily`, `manual`, `needs`, `harness`, `gpu`, `flaky`, `needs-plain`)
  and by package, so you see what is being skipped and why.
- **Hotspots**: the topic files with the most ignored rows — the biggest
  clusters of unfinished work, and where to start next.

Row parsing is reused from `tools/ci/ignored_tests.py` (`listed_entries`), the
same reader the guard `tools/ci/check_ignored_test_rows.py` uses, so the
aggregate is always consistent with the policy — no drift to a second parser.

Usage:
    python tools/parity_health.py                 # full dashboard
    python tools/parity_health.py --json          # machine-readable
    python tools/parity_health.py --top 20        # show more hotspots
    python tools/parity_health.py --packages 5    # show more packages

Exit status is 0 on a successful report. A malformed or duplicate policy row
makes the shared reader exit non-zero first (the guard owns that); this tool
does not re-validate, it summarizes.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from tools.ci import ignored_tests  # noqa: E402  (path set above)

TOOLS = ROOT / "tools"

# Marks a row can carry, in a stable display order, with a short label.
MARK_LABELS = (
    ("daily", "daily (moved out of verify, must pass)"),
    ("manual", "manual (run by hand or its named workflow)"),
    ("needs", "needs (harness-provided input)"),
    ("harness", "harness (parity harness step)"),
    ("gpu", "gpu (needs a graphics adapter)"),
    ("flaky", "flaky (allowed to pass or fail)"),
    ("needs-plain", "needs-plain (not ignored, needs input)"),
    (None, "known failure (no mark)"),
)


def inventory_harnesses(tools_dir: Path = TOOLS) -> dict:
    """Count parity harnesses and corpus scripts, grouped by topic.

    A parity harness is `test_<topic>_parity.py`; a corpus script is
    `<topic>_corpus.py`. The topic is the filename with the prefix, the
    `_parity`/`_corpus` suffix and the `.py` removed. `tools_dir` defaults to
    the repo's `tools/`; tests pass a fixture directory.
    """
    parity: list[str] = sorted(
        p.name[len("test_"):-len("_parity.py")]
        for p in tools_dir.glob("test_*_parity.py")
    )
    corpus: list[str] = sorted(
        p.name[:-len("_corpus.py")]
        for p in tools_dir.glob("*_corpus.py")
    )
    return {
        "parity_count": len(parity),
        "corpus_count": len(corpus),
        "parity_topics": parity,
        "corpus_topics": corpus,
    }


def load_rows():
    """Every ignored-test policy row, via the shared reader (validates)."""
    return ignored_tests.listed_entries()


def aggregate(rows) -> dict:
    """Group rows by mark, package and topic file for the dashboard."""
    by_mark = Counter(row.mark for row in rows)
    by_package = Counter(row.package for row in rows)
    by_file: dict[str, int] = defaultdict(int)
    for row in rows:
        by_file[row.file] += 1
    # Topic = the file's stem (`ignored-tests/<topic>.txt` -> `<topic>`).
    by_topic: dict[str, int] = defaultdict(int)
    for row in rows:
        by_topic[Path(row.file).stem] += 1
    hotspots = sorted(by_topic.items(), key=lambda pair: (-pair[1], pair[0]))
    return {
        "total_rows": len(rows),
        "total_files": len(by_file),
        "by_mark": dict(by_mark),
        "by_package": dict(by_package),
        "hotspots": hotspots,
    }


def render(inventory: dict, agg: dict, top: int, packages: int) -> str:
    lines: list[str] = []
    lines.append("Parity health summary")
    lines.append("")

    lines.append(
        f"harnesses: {inventory['parity_count']} parity "
        f"({inventory['corpus_count']} corpus scripts) in tools/"
    )
    lines.append(
        f"ignored rows: {agg['total_rows']} rows across "
        f"{agg['total_files']} files (tools/ci/ignored-tests/)"
    )
    lines.append("")

    lines.append("Ignored rows by mark:")
    for mark, label in MARK_LABELS:
        count = agg["by_mark"].get(mark, 0)
        if count:
            lines.append(f"  {count:>5}  {label}")
    lines.append("")

    lines.append("Ignored rows by package (top):")
    for package, count in sorted(agg["by_package"].items(),
                                 key=lambda pair: (-pair[1], pair[0]))[:packages]:
        lines.append(f"  {count:>5}  {package}")
    lines.append("")

    lines.append(f"Hotspots (most ignored rows, top {top}):")
    for topic, count in agg["hotspots"][:top]:
        lines.append(f"  {count:>5}  {topic}")

    return "\n".join(lines).rstrip() + "\n"


def normalize_marks(by_mark: dict) -> dict[str, int]:
    """Stringify mark keys for JSON: an unmarked known failure (None) becomes
    `"known_failure"`. JSON object keys must be strings, and `sort_keys` cannot
    order a mixed `None`/`str` key set.
    """
    return {(mark if mark is not None else "known_failure"): count
            for mark, count in by_mark.items()}


def main(argv: list[str] | None = None, tools_dir: Path = TOOLS) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--json", action="store_true",
                        help="emit machine-readable JSON")
    parser.add_argument("--top", type=int, default=10,
                        help="how many hotspots to show (default 10)")
    parser.add_argument("--packages", type=int, default=10,
                        help="how many packages to show (default 10)")
    args = parser.parse_args(argv)

    inventory = inventory_harnesses(tools_dir)
    rows = load_rows()
    agg = aggregate(rows)

    if args.json:
        # by_mark mixes str marks with None (an unmarked known failure); JSON
        # keys must be strings, so normalize None before dumping (sort_keys
        # also cannot order a mixed None/str key set).
        by_mark = normalize_marks(agg["by_mark"])
        print(json.dumps({
            "harnesses": {
                "parity_count": inventory["parity_count"],
                "corpus_count": inventory["corpus_count"],
            },
            "ignored": {**agg, "by_mark": by_mark},
        }, indent=2, sort_keys=True))
    else:
        print(render(inventory, agg, args.top, args.packages), end="")
    return 0


if __name__ == "__main__":
    sys.exit(main())
