#!/usr/bin/env python3
"""Check or test selected Rust crates, without replacing Nexa's full gates."""
from __future__ import annotations

import argparse
import os
import re
import shlex
import subprocess
import sys
import tomllib
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[1]


def git(*args: str) -> bytes:
    result = subprocess.run(["git", *args], cwd=ROOT, capture_output=True)
    if result.returncode:
        raise ValueError(f"git {args[0]}: {os.fsdecode(result.stderr).strip()}")
    return result.stdout


def workspace_members() -> dict[PurePosixPath, str]:
    with (ROOT / "Cargo.toml").open("rb") as file:
        members = tomllib.load(file)["workspace"]["members"]
    packages = {}
    for member in members:
        path = PurePosixPath(member)
        if not path.parts or path.is_absolute() or ".." in path.parts or any(
            char in member for char in "*?[]"
        ):
            raise ValueError(f"unsupported workspace member {member!r}")
        with (ROOT.joinpath(*path.parts) / "Cargo.toml").open("rb") as file:
            packages[path] = tomllib.load(file)["package"]["name"]
    return packages


def changed_paths(base: str) -> set[PurePosixPath]:
    commit = git("rev-parse", "--verify", "--end-of-options", f"{base}^{{commit}}")
    revision = commit.strip().decode("ascii")
    flags = ("--name-only", "--no-renames", "--no-ext-diff", "--no-textconv",
             "--ignore-submodules=none", "-z")
    paths = (
        git("diff", *flags, revision, "--")
        + git("diff", "--cached", *flags, revision, "--")
        + git("ls-files", "--others", "--exclude-standard", "-z", "--")
    )
    return {PurePosixPath(os.fsdecode(path)) for path in paths.split(b"\0") if path}


def run_filtered_test(command: list[str]) -> int:
    passed = 0
    with subprocess.Popen(
        command, cwd=ROOT, stdout=subprocess.PIPE, text=True, errors="replace"
    ) as process:
        assert process.stdout is not None
        for line in process.stdout:
            print(line, end="", flush=True)
            if match := re.match(r"^test result: ok\. (\d+) passed;", line):
                passed += int(match[1])
        status = process.wait()
    if status == 0 and not passed:
        print("check-changed: filter matched no executed passing test", file=sys.stderr)
        return 2
    return status


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--crate", action="append", help="explicit workspace crate; repeatable")
    source.add_argument("--base", metavar="REF", help="compare to REF instead of HEAD")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--lib-tests", action="store_true", help="run library unit tests")
    action.add_argument("--test", metavar="NAME", help="run one integration test target")
    parser.add_argument("--filter", help="test name substring; check the number of matches")
    parser.add_argument("--offline", action="store_true", help="do not fetch Cargo dependencies")
    parser.add_argument("--dry-run", action="store_true", help="print plan without running Cargo")
    args = parser.parse_args()
    testing = args.lib_tests or args.test is not None
    if args.filter is not None and (not testing or not args.filter or args.filter.startswith("-")):
        parser.error("--filter requires a non-option substring and --lib-tests or --test")
    if args.test is not None and (not args.test or args.test.startswith("-")):
        parser.error("--test requires a named test target")
    try:
        members = workspace_members()
        if args.crate:
            crates = set(args.crate)
            unknown = crates - set(members.values())
            if unknown:
                raise ValueError(f"unknown workspace crates: {', '.join(sorted(unknown))}")
        else:
            crates = set()
            unmapped = []
            roots = sorted(members, key=lambda member: len(member.parts), reverse=True)
            for path in sorted(changed_paths(args.base or "HEAD")):
                root = next((root for root in roots if path.is_relative_to(root)), None)
                if root is None:
                    unmapped.append(repr(path.as_posix()))
                else:
                    crates.add(members[root])
            if unmapped:
                raise ValueError(
                    "changes outside crate roots: " + ", ".join(unmapped)
                    + "; use the relevant full gate or choose --crate explicitly"
                )
        if not crates:
            print("No changed crate; no checks ran.")
            return 0
        if args.test is not None and len(crates) != 1:
            raise ValueError("use one --crate for a named integration test target")
        command = [sys.executable, str(ROOT / "scripts/cargo-safe.py"),
                   "test" if testing else "check", "--locked"]
        if args.offline:
            command.append("--offline")
        for crate in sorted(crates):
            command.extend(["-p", crate])
        if args.lib_tests:
            command.append("--lib")
        elif args.test is not None:
            command.extend(["--test", args.test])
        else:
            command.append("--all-targets")
        if args.filter is not None:
            command.extend(["--", args.filter])
        print("Selected crates only. No reverse dependents or native/release gates.", flush=True)
        print(subprocess.list2cmdline(command) if os.name == "nt" else shlex.join(command), flush=True)
        if args.dry_run:
            return 0
        if args.filter is not None:
            return run_filtered_test(command)
        return subprocess.run(command, cwd=ROOT).returncode
    except (OSError, ValueError, KeyError) as error:
        print(f"check-changed: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
