#!/usr/bin/env python3
"""Render a GitHub release log containing every commit since the prior release."""

from __future__ import annotations

import os
import re
import subprocess
import sys

RELEASE_TAG = re.compile(r"^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")


def git(*args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(["git", *args], check=False, capture_output=True, text=True)
    if check and result.returncode != 0:
        detail = result.stderr.strip() or f"git {' '.join(args)} failed"
        raise SystemExit(detail)
    return result


def tag_version(tag: str) -> tuple[int, int, int] | None:
    match = RELEASE_TAG.fullmatch(tag)
    if match is None:
        return None
    return tuple(map(int, match.groups()))


def backtick_delimiter(message: str, minimum: int) -> str:
    """Choose a Markdown code delimiter that the commit text cannot close."""
    longest = max((len(run) for run in re.findall(r"`+", message)), default=0)
    return "`" * max(minimum, longest + 1)


def render_commit(reference: str, subject: str, body: str) -> str:
    # GitHub credits @mentions in release notes. Render commit messages as
    # literal text so annotations and usernames cannot become mentions.
    subject = subject.strip()
    delimiter = backtick_delimiter(subject, 1)
    lines = [f"- {reference} {delimiter} {subject} {delimiter}"]
    if body := body.rstrip():
        fence = backtick_delimiter(body, 3)
        lines.extend(["", f"  {fence}text"])
        lines.extend(f"  {line}" for line in body.splitlines())
        lines.extend([f"  {fence}", ""])
    return "\n".join(lines)


def previous_release(target: str, target_version: tuple[int, int, int]) -> str | None:
    tags = git("tag", "--list", "v*").stdout.splitlines()
    candidates: list[tuple[tuple[int, int, int], str]] = []
    for candidate in tags:
        version = tag_version(candidate)
        if version is None or version >= target_version:
            continue
        commit = git("rev-parse", "--verify", f"refs/tags/{candidate}^{{commit}}", check=False)
        if commit.returncode != 0:
            continue
        ancestor = git("merge-base", "--is-ancestor", commit.stdout.strip(), target, check=False)
        if ancestor.returncode == 0:
            candidates.append((version, candidate))
    if not candidates:
        return None
    return max(candidates)[1]


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit("usage: python3 scripts/release_notes.py vMAJOR.MINOR.PATCH")

    tag = sys.argv[1]
    version = tag_version(tag)
    if version is None:
        raise SystemExit(f"invalid release tag: {tag!r}; expected vMAJOR.MINOR.PATCH")

    target_result = git("rev-parse", "--verify", f"refs/tags/{tag}^{{commit}}", check=False)
    if target_result.returncode != 0:
        raise SystemExit(f"release tag {tag} does not exist in this checkout")
    target = target_result.stdout.strip()

    previous = previous_release(target, version)
    revision_range = f"{previous}..{target}" if previous else target
    hashes = git("log", "--reverse", "--format=%H", revision_range).stdout.splitlines()

    print(f"# Nexa {tag.removeprefix('v')}")
    if previous:
        print(f"Changes since `{previous}`.\n")
    else:
        print("Changes from the beginning of the repository history.\n")
    print("## Commit log\n")

    repository = os.environ.get("GITHUB_REPOSITORY")
    server = os.environ.get("GITHUB_SERVER_URL", "https://github.com").rstrip("/")
    for commit_hash in hashes:
        details = git("show", "-s", "--format=%s%x00%b", commit_hash).stdout
        subject, _, body = details.partition("\x00")
        short_hash = commit_hash[:7]
        if repository:
            reference = f"[`{short_hash}`]({server}/{repository}/commit/{commit_hash})"
        else:
            reference = f"`{short_hash}`"
        print(render_commit(reference, subject, body))

    if not hashes:
        print("No commits were found since the previous release.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
