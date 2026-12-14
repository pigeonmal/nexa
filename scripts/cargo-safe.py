#!/usr/bin/env python3
"""Run Cargo with a shared target directory and bounded artifact retention."""

from __future__ import annotations

import hashlib
import os
import shlex
import subprocess
import sys
from pathlib import Path
from tempfile import gettempdir

try:
    import fcntl
except ImportError:  # pragma: no cover - used on Windows hosts
    fcntl = None
    import msvcrt


ROOT = Path(__file__).resolve().parents[1]
CLEAN_AT = 10 * 1024**3
BLOCK_AT = 20 * 1024**3
NON_BUILD_COMMANDS = {
    "clean",
    "config",
    "fmt",
    "help",
    "locate-project",
    "metadata",
    "read-manifest",
    "search",
    "tree",
    "version",
}


class GuardError(RuntimeError):
    pass


def parse_target_dir(args: list[str], cwd: Path, env: dict[str, str]):
    """Remove Cargo's target-dir option and return its canonical directory."""
    forwarded: list[str] = []
    requested: str | None = None
    index = 0
    while index < len(args):
        value = args[index]
        if value == "--":
            forwarded.extend(args[index:])
            break
        if value == "--target-dir":
            if index + 1 >= len(args):
                raise GuardError("--target-dir requires a directory")
            requested = args[index + 1]
            index += 2
            continue
        if value.startswith("--target-dir="):
            requested = value.partition("=")[2]
            if not requested:
                raise GuardError("--target-dir requires a directory")
            index += 1
            continue
        forwarded.append(value)
        index += 1

    requested = requested or env.get("CARGO_TARGET_DIR")
    target = Path(requested).expanduser() if requested else ROOT / "target"
    if not target.is_absolute():
        target = cwd / target
    target = target.resolve(strict=False)
    env["CARGO_TARGET_DIR"] = str(target)
    return target, forwarded


def usage_bytes(target: Path) -> int:
    if not target.exists():
        return 0
    result = subprocess.run(
        ["du", "-sk", str(target)],
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    if result.returncode:
        raise GuardError(
            f"cannot measure Cargo target directory {target}: {result.stderr.strip()}"
        )
    try:
        return int(result.stdout.split()[0]) * 1024
    except (IndexError, ValueError) as error:
        raise GuardError(f"unexpected `du` output for {target}: {result.stdout!r}") from error


def format_size(size: int) -> str:
    return f"{size / 1024**3:.2f} GiB"


def validate_cleanup_target(target: Path) -> None:
    root = Path(target.anchor)
    home = Path.home().resolve()
    if target in {root, home, ROOT}:
        raise GuardError(f"refusing to clean protected directory {target}")
    if target.name.lower() in {
        "tmp",
        "private",
        "var",
        "users",
        "home",
        "opt",
        "usr",
        "volumes",
        "workspace",
        "workspaces",
    } or not any(token in target.name.lower() for token in ("target", "cargo")):
        raise GuardError(
            f"refusing automatic cleanup of non-dedicated Cargo directory {target}; "
            "use a dedicated directory named for Cargo or its target artifacts"
        )
    try:
        ROOT.relative_to(target)
    except ValueError:
        pass
    else:
        raise GuardError(
            f"refusing to clean {target}, which contains the Nexa workspace"
        )

    if target.exists() and not any(
        (target / marker).is_file() and not (target / marker).is_symlink()
        for marker in ("CACHEDIR.TAG", ".rustc_info.json")
    ):
        raise GuardError(
            f"refusing automatic cleanup because {target} has no Cargo cache marker; "
            "inspect it and run `cargo clean --target-dir <path>` manually if appropriate"
        )


def cargo_command() -> list[str]:
    configured = os.environ.get("CARGO", "cargo")
    command = shlex.split(configured)
    if not command:
        raise GuardError("CARGO is empty")
    return command


def command_verb(args: list[str]) -> str | None:
    commands = NON_BUILD_COMMANDS | {
        "bench",
        "build",
        "check",
        "install",
        "package",
        "publish",
        "run",
        "rustc",
        "test",
    }
    return next((arg for arg in args if arg in commands), None)


def lock_path(target: Path) -> Path:
    identity = hashlib.sha256(os.fsencode(str(target))).hexdigest()[:20]
    uid = os.getuid() if hasattr(os, "getuid") else 0
    lock_root = Path("/tmp") if os.name == "posix" else Path(gettempdir())
    return lock_root.resolve() / f"nexa-cargo-safe-{uid}-{identity}.lock"


def acquire_lock(lock) -> None:
    if fcntl is not None:
        fcntl.flock(lock.fileno(), fcntl.LOCK_EX)
    else:  # pragma: no cover - used on Windows hosts
        lock.seek(0)
        if lock.read(1) == "":
            lock.seek(0)
            lock.write("0")
            lock.flush()
        lock.seek(0)
        msvcrt.locking(lock.fileno(), msvcrt.LK_LOCK, 1)


def clean_target(cargo: list[str], target: Path, env: dict[str, str]) -> tuple[int, str, str]:
    validate_cleanup_target(target)
    result = subprocess.run(
        [*cargo, "clean", "--target-dir", str(target)],
        cwd=ROOT,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        check=False,
    )
    # Keep Cargo's JSON build output clean when the guard wraps a JSON message run.
    if result.stdout:
        print(result.stdout, end="", file=sys.stderr)
    if result.stderr:
        print(result.stderr, end="", file=sys.stderr)
    return result.returncode, result.stdout, result.stderr


def run(args: list[str]) -> int:
    cwd = Path.cwd().resolve()
    env = os.environ.copy()
    target, cargo_args = parse_target_dir(args, cwd, env)
    env["CARGO_PROFILE_DEV_DEBUG"] = "0"
    env["CARGO_PROFILE_DEV_INCREMENTAL"] = "false"
    env["CARGO_PROFILE_TEST_DEBUG"] = "0"
    env["CARGO_PROFILE_TEST_INCREMENTAL"] = "false"
    cargo = cargo_command()
    verb = command_verb(cargo_args)

    if len(args) == 1 and args[0] == "status":
        print(f"Cargo target: {target} ({format_size(usage_bytes(target))})")
        return 0

    if verb in {"help", "version"} or cargo_args in (["--help"], ["-h"], ["--version"], ["-V"]):
        return subprocess.run([*cargo, *cargo_args], cwd=cwd, env=env, check=False).returncode

    command = [*cargo, *cargo_args]
    if verb == "clean":
        validate_cleanup_target(target)
        lock_file = lock_path(target)
        lock_file.parent.mkdir(parents=True, exist_ok=True)
        with lock_file.open("a+") as lock:
            acquire_lock(lock)
            return subprocess.run(command, cwd=cwd, env=env, check=False).returncode
    if verb in NON_BUILD_COMMANDS:
        return subprocess.run(command, cwd=cwd, env=env, check=False).returncode

    lock_file = lock_path(target)
    lock_file.parent.mkdir(parents=True, exist_ok=True)
    with lock_file.open("a+") as lock:
        acquire_lock(lock)
        before = usage_bytes(target)
        print(f"Cargo target before build: {format_size(before)} ({target})", file=sys.stderr)
        if before > CLEAN_AT:
            print(
                f"Target is above 10 GiB; cleaning Cargo artifacts before building.",
                file=sys.stderr,
            )
            status, _, _ = clean_target(cargo, target, env)
            after_clean = usage_bytes(target)
            print(
                f"Cargo target after cleanup: {format_size(after_clean)}",
                file=sys.stderr,
            )
            if status or after_clean > BLOCK_AT:
                raise GuardError(
                    f"build blocked: cleanup did not bring {target} below 20 GiB; "
                    f"current usage is {format_size(after_clean)}"
                )

        status = subprocess.run(command, cwd=cwd, env=env, check=False).returncode
        after = usage_bytes(target)
        print(f"Cargo target after build: {format_size(after)}", file=sys.stderr)
        if after > BLOCK_AT:
            print(
                "Cargo target is above 20 GiB. The next guarded build will clean it "
                "before compiling.",
                file=sys.stderr,
            )
        return status


def main() -> int:
    try:
        return run(sys.argv[1:])
    except GuardError as error:
        print(f"cargo-safe: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
