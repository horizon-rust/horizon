#!/usr/bin/env python3
"""One automated pull request review by DeepSeek through OpenCode (`.github/workflows/ai-review.yml`).

    ai_review.py collect    writes `.ai-review/pr.json` (the API's title, description, files) and
                            `.ai-review/diff.patch` (the API's diff); nothing of the pull request runs
    ai_review.py post       posts or edits one comment with the model's review (or why it didn't run)

The workflow runs on `pull_request_target` and `issue_comment` from main: this script reads the API
and the checkout is main, never the pull request's head. The model reaches the change only as the two
files above, which the `ai-review` agent (`.opencode/agents/ai-review.md`) reads with no shell, no
edit and no access outside the checkout. The comment is advice like any bot review: it approves
nothing and blocks nothing. It is edited on every re-review, never repeated.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

MARKER = "<!-- ai-review -->"
HEADER = "🤖 Agent: Automated review by OpenCode (advice only: it approves and blocks nothing)."
MAX_DIFF = 200_000  # bytes of the patch handed to the model
MAX_COMMENT = 60_000  # bytes, under GitHub's 65536-byte comment limit
TRUNCATED = "_… truncated to fit GitHub's comment limit; the workflow run has the log._"
ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
MENTION = re.compile(r"@(?=[A-Za-z0-9])")
REVIEW_HEADING = re.compile(r"(?m)^## Review\s*$")
FIELDS = ("number,title,body,author,baseRefName,headRefName,headRefOid,isDraft,"
          "additions,deletions,changedFiles,labels,closingIssuesReferences,files,url")
ROOT = Path(".ai-review")


def env(name: str, default: str = "") -> str:
    return os.environ.get(name, default).strip()


def gh(*args: str) -> bytes:
    """The gh command's stdout, failing loudly: the token comes from GH_TOKEN."""
    return subprocess.run(["gh", *args], check=True, capture_output=True).stdout


def collect() -> int:
    repo, pr = env("REPO"), env("PR")
    meta = json.loads(gh("pr", "view", pr, "--repo", repo, "--json", FIELDS))
    ROOT.mkdir(parents=True, exist_ok=True)
    (ROOT / "pr.json").write_text(json.dumps(meta, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    diff = gh("pr", "diff", pr, "--repo", repo)
    note = ""
    if len(diff) > MAX_DIFF:
        # A byte cut can land inside a character; drop the broken tail so the patch stays readable.
        diff = diff[:MAX_DIFF].decode(errors="ignore").encode()
        note = ("\n\n[The diff was truncated here; the pull request has more. Review what is above "
                "and say that the rest was not reviewed.]\n")
    (ROOT / "diff.patch").write_text((diff.decode(errors="replace") + note), encoding="utf-8")
    print(f"#{pr}: {meta.get('changedFiles', 0)} files, {len(diff) + len(note.encode())} bytes of diff")
    return 0


def clean(text: str) -> str:
    """The model's output without terminal escapes; mentions broken so a diff can't ping anyone."""
    text = ANSI.sub("", text).strip()
    return MENTION.sub("@\u200b", text)


def strip_preamble(text: str) -> str:
    """The review itself: drop a line like "I'll start by reading…" above the `## Review` heading."""
    heading = REVIEW_HEADING.search(text)
    return text[heading.start():] if heading and heading.start() else text


def fit(text: str, limit: int) -> str:
    """At most `limit` bytes, cut at a line boundary, with a note when something was cut."""
    raw = text.encode()
    if len(raw) <= limit:
        return text
    room = max(0, limit - len(TRUNCATED.encode()) - 2)  # 2 for the blank line before the note
    cut = raw[:room].decode(errors="ignore").rsplit("\n", 1)[0]
    return f"{cut}\n\n{TRUNCATED}"


def footer(model: str, sha: str, run_url: str) -> str:
    parts = []
    if model:
        parts.append(f"Model `{model}`")
    if sha:
        parts.append(f"commit `{sha[:12]}`")
    if run_url:
        parts.append(f"[workflow run]({run_url})")
    return "\n\n---\n<sub>" + " · ".join(parts) + "</sub>" if parts else ""


def format_comment(body: str, model: str = "", sha: str = "", run_url: str = "") -> str:
    """The comment this bot owns: the agent mark first, a hidden marker, then the model's review."""
    tail = footer(model, sha, run_url)
    prefix = f"{HEADER}\n\n{MARKER}\n\n"
    budget = MAX_COMMENT - len(prefix.encode()) - len(tail.encode())
    return f"{prefix}{fit(clean(body), budget)}{tail}"


def reason() -> str:
    """Why the review is missing, from the CLI's own last words (`opencode.log`), one short line."""
    log = ROOT / "opencode.log"
    if not log.exists():
        return ""
    lines = [ANSI.sub("", line).strip() for line in log.read_text(encoding="utf-8", errors="replace").splitlines()]
    lines = [line for line in lines if line and not line.startswith((">", "+", "["))]
    text = lines[-1] if lines else ""
    return MENTION.sub("@\u200b", text[:300])


def unavailable(status: str, run_url: str = "", log: str = "") -> str:
    tail = f" The [workflow run]({run_url}) has its log." if run_url else ""
    why = f"\n\n> {log}" if log else ""
    return (f"The automated review did not run this time (`{status or 'no output'}`).{tail}{why}\n\n"
            "Comment `/review` to try again, or review this pull request by hand.")


def post() -> int:
    repo, pr = env("REPO"), env("PR")
    status = env("REVIEW_STATUS", "success")
    review = ROOT / "review.md"
    body = clean(review.read_text(encoding="utf-8", errors="replace")) if review.exists() else ""
    body = strip_preamble(body)
    ran = bool(body)
    if not body:
        body = unavailable(status, env("RUN_URL"), reason())
    sha = env("HEAD_SHA")
    if not sha and (ROOT / "pr.json").exists():
        sha = json.loads((ROOT / "pr.json").read_text(encoding="utf-8")).get("headRefOid", "")
    comment = format_comment(body, env("MODEL"), sha, env("RUN_URL"))

    ROOT.mkdir(parents=True, exist_ok=True)
    path = (ROOT / "comment.md").resolve()
    path.write_text(comment + "\n", encoding="utf-8")
    gh("pr", "comment", pr, "--repo", repo, "--edit-last", "--create-if-none", "--body-file", str(path))
    print(f"#{pr}: {'posted the review' if ran else 'posted that the review did not run'}")
    return 0


def main(argv: list[str]) -> int:
    if len(argv) != 2 or argv[1] not in {"collect", "post"}:
        print(__doc__, file=sys.stderr)
        return 2
    return collect() if argv[1] == "collect" else post()


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
