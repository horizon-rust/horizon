#!/usr/bin/env python3
"""Finds the SignPath request windows-release.yml looks at, and the reservations to give up.

For a release, windows-signing.yml makes an annotated tag launcher@<version> whose message names its run, and leaves an
artifact named `signing-request.<version>.<request id>` in that run. launcher.yml's tags are never annotated, so a tag
that took a number given back earlier is not mistaken for a reservation. Only the newest request counts. Writes to
$GITHUB_OUTPUT: request, version, tag, ref (the tag object) and head (the commit) of the request to look at, nothing
when there is none, and drop, the reservations to delete as <tag>:<ref>: of a request that a newer one or a newer
Windows release replaced, and of one that waited longer than MAX_WAIT.
"""
import datetime as dt
import json
import os
import re
import subprocess

REPO = os.environ.get("GITHUB_REPOSITORY", "horizon-rust/horizon")
NAME = re.compile(r"signing-request\.(\d+\.\d+\.\d+)\.([0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})")
TAG = re.compile(r"launcher@(\d+\.\d+\.\d+)")
MESSAGE = re.compile(r"windows-signing run (\d+)")
MAX_WAIT = dt.timedelta(days=3)
WINDOWS_FILE = "horizon-launcher-windows-x64.zip"
# The 100 newest launcher tags: more than a week of releases. Releases are asked for by date only to save the calls
# for each one below.
QUERY = """query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) {
  refs(refPrefix: "refs/tags/", query: "launcher@", first: 100, orderBy: {field: TAG_COMMIT_DATE, direction: DESC}) {
    nodes { name target { __typename oid ... on Tag { message tagger { date } target { oid } } } } }
  releases(first: 100, orderBy: {field: CREATED_AT, direction: DESC}) { nodes {
    tagName isDraft releaseAssets(first: 50) { nodes { name } } } } } }"""


def gh(*args):
    """The answer to a GitHub API call, or None for a 404."""
    done = subprocess.run(["gh", "api", *args], capture_output=True, text=True)
    if done.returncode == 0:
        return json.loads(done.stdout)
    if "(HTTP 404)" in done.stderr:
        return None
    raise SystemExit(f"gh api {args[0]}: {done.stderr.strip()}")


def when(text):
    return dt.datetime.fromisoformat(text.replace("Z", "+00:00"))


def number(version):
    return tuple(int(part) for part in version.split("."))


def reservations(get=gh):
    """windows-signing.yml's tags without a release, highest version first, each with its request (None: its run has
    none yet) and whether a newer Windows release is out already."""
    owner, name = REPO.split("/")
    repository = get("graphql", "-f", f"query={QUERY}", "-f", f"owner={owner}", "-f", f"name={name}")["data"]["repository"]
    released = {release["tagName"] for release in repository["releases"]["nodes"] if not release["isDraft"]}
    windows = max((number(match[1]) for release in repository["releases"]["nodes"]
                   if not release["isDraft"] and (match := TAG.fullmatch(release["tagName"]))
                   and any(asset["name"] == WINDOWS_FILE for asset in release["releaseAssets"]["nodes"])), default=(0,))
    found = []
    for node in repository["refs"]["nodes"]:
        target, tag = node["target"], TAG.fullmatch(node["name"])
        if not tag or target["__typename"] != "Tag" or node["name"] in released:
            continue
        message = MESSAGE.fullmatch(target["message"].strip())
        if not message or get(f"repos/{REPO}/releases/tags/{node['name']}") is not None:
            continue
        run = get(f"repos/{REPO}/actions/runs/{message[1]}")
        # A tag anybody else made is neither published nor deleted.
        if run is None or (run["path"], run["head_branch"], run["head_sha"], run["head_repository"]["full_name"]) != (
                ".github/workflows/windows-signing.yml", "main", target["target"]["oid"], REPO):
            print(f"::warning::{node['name']} is not from a run of windows-signing.yml on main")
            continue
        entry = {"version": tag[1], "tag": node["name"], "ref": target["oid"], "head": target["target"]["oid"],
                 "outdated": number(tag[1]) < windows, "request": None, "at": when(target["tagger"]["date"])}
        artifacts = get(f"repos/{REPO}/actions/runs/{message[1]}/artifacts?per_page=100")["artifacts"]
        # A run that was started again can have several: its newest, and none from before this tag (its number was
        # given back in between).
        for artifact in sorted(artifacts, key=lambda artifact: when(artifact["created_at"])):
            at, match = when(artifact["created_at"]), NAME.fullmatch(artifact["name"])
            if match and match[1] == tag[1] and at >= when(target["tagger"]["date"]):
                entry |= {"request": match[2], "at": at}
        found.append(entry)
    # By version, not by when the request came: an older build that took longer never replaces a newer one.
    return sorted(found, key=lambda entry: number(entry["version"]), reverse=True)


def choose(found, now):
    """(the request to look at or None, the reservations to drop) of `found`, highest version first."""
    current, drop, newest = None, [], True
    for entry in found:
        waiting = now - entry["at"] <= MAX_WAIT
        if entry["outdated"]:
            keep = False
        elif entry["request"] is None:
            # Its run is still building, or ended without cleaning up.
            keep = waiting
        else:
            keep = newest and waiting
            current = entry if keep else current
            newest = False
        if not keep:
            drop.append(f"{entry['tag']}:{entry['ref']}")
    return current, drop


def main():
    current, drop = choose(reservations(), dt.datetime.now(dt.timezone.utc))
    lines = [f"{key}={(current or {}).get(key, '')}" for key in ("request", "version", "tag", "ref", "head")]
    lines.append(f"drop={' '.join(drop)}")
    print("\n".join(lines))
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        output.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
