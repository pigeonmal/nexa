#!/usr/bin/env python3
"""Set or check the single Nexa toolchain version across release metadata."""

from __future__ import annotations

import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
VERSION_RE = re.compile(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\Z")


def workspace_packages() -> tuple[str, set[str]]:
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text())
    version = manifest["workspace"]["package"]["version"]
    names = set()
    for member in manifest["workspace"]["members"]:
        crate = tomllib.loads((ROOT / member / "Cargo.toml").read_text())
        names.add(crate["package"]["name"])
    return version, names


def failures(expected: str | None = None) -> list[str]:
    cargo_version, names = workspace_packages()
    version = expected or cargo_version
    issues = []
    if cargo_version != version:
        issues.append(f"Cargo workspace version is {cargo_version}, expected {version}")
    for member in tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["members"]:
        manifest_path = ROOT / member / "Cargo.toml"
        package = tomllib.loads(manifest_path.read_text())["package"]
        crate_version = package.get("version")
        if not (isinstance(crate_version, dict) and crate_version.get("workspace") is True):
            issues.append(f"{manifest_path.relative_to(ROOT)} must inherit the workspace version")

    lock_text = (ROOT / "Cargo.lock").read_text()
    for block in re.findall(r"(?ms)^\[\[package\]\]\n(.*?)(?=^\[\[package\]\]|\Z)", lock_text):
        name = re.search(r'^name = "([^"]+)"$', block, re.M)
        package_version = re.search(r'^version = "([^"]+)"$', block, re.M)
        source = re.search(r"^source = ", block, re.M)
        if name and package_version and not source and name.group(1) in names:
            if package_version.group(1) != version:
                issues.append(f"Cargo.lock has {name.group(1)} {package_version.group(1)}")

    extension = json.loads((ROOT / "editors/vscode/package.json").read_text())
    extension_lock = json.loads((ROOT / "editors/vscode/package-lock.json").read_text())
    if extension.get("version") != version:
        issues.append(f"VS Code package.json version is {extension.get('version')}")
    if extension_lock.get("version") != version or extension_lock["packages"][""].get("version") != version:
        issues.append("VS Code package-lock.json version does not match")
    readme = (ROOT / "editors/vscode/README.md").read_text()
    if not re.search(r"\*\*Extension:\*\* " + re.escape(version) + r"(?:\s|$)", readme):
        issues.append("VS Code extension README version does not match")
    lsp = (ROOT / "crates/nexa-lsp/src/server.rs").read_text()
    if '"version": env!("CARGO_PKG_VERSION")' not in lsp:
        issues.append("LSP server metadata must use CARGO_PKG_VERSION")
    release_guide = (ROOT / "docs/release-checklist.md").read_text()
    if not re.search(r"\*\*Current release\*\*: `" + re.escape(version) + r"`", release_guide):
        issues.append("docs/release-checklist.md current release version does not match")
    return issues


def set_version(version: str) -> None:
    if not VERSION_RE.fullmatch(version):
        raise SystemExit("usage: python3 scripts/version.py MAJOR.MINOR.PATCH")
    cargo_path = ROOT / "Cargo.toml"
    cargo, count = re.subn(
        r'(?ms)(^\[workspace\.package\]\s*\n.*?^version = ")[^"]+("\s*$)',
        rf"\g<1>{version}\g<2>",
        cargo_path.read_text(),
        count=1,
    )
    if count != 1:
        raise SystemExit("could not find [workspace.package].version in Cargo.toml")

    workspace = tomllib.loads(cargo)["workspace"]
    names = {
        tomllib.loads((ROOT / member / "Cargo.toml").read_text())["package"]["name"]
        for member in workspace["members"]
    }
    lock_path = ROOT / "Cargo.lock"
    lock = lock_path.read_text()

    def update_lock(block_match: re.Match[str]) -> str:
        block = block_match.group(0)
        name = re.search(r'^name = "([^"]+)"$', block, re.M)
        source = re.search(r"^source = ", block, re.M)
        if not name or source or name.group(1) not in names:
            return block
        return re.sub(r'(^version = ")[^"]+("$)', rf"\g<1>{version}\g<2>", block, count=1, flags=re.M)

    lock = re.sub(r"(?ms)^\[\[package\]\]\n.*?(?=^\[\[package\]\]|\Z)", update_lock, lock)

    package_path = ROOT / "editors/vscode/package.json"
    package = json.loads(package_path.read_text())
    package["version"] = version
    package_text = json.dumps(package, indent=2) + "\n"

    lock_path = ROOT / "editors/vscode/package-lock.json"
    package_lock = json.loads(lock_path.read_text())
    package_lock["version"] = version
    package_lock["packages"][""]["version"] = version
    package_lock_text = json.dumps(package_lock, indent=2) + "\n"

    readme_path = ROOT / "editors/vscode/README.md"
    readme, count = re.subn(
        r"(\*\*Extension:\*\* )[0-9]+\.[0-9]+\.[0-9]+",
        rf"\g<1>{version}",
        readme_path.read_text(),
        count=1,
    )
    if count != 1:
        raise SystemExit("could not find the Extension version in editors/vscode/README.md")

    release_path = ROOT / "docs/release-checklist.md"
    release_guide, count = re.subn(
        r"(\*\*Current release\*\*: `)[0-9]+\.[0-9]+\.[0-9]+(`)",
        rf"\g<1>{version}\g<2>",
        release_path.read_text(),
        count=1,
    )
    if count != 1:
        raise SystemExit("could not find the current release version in docs/release-checklist.md")

    # Validate all inputs before changing any source-of-truth files.
    cargo_path.write_text(cargo)
    (ROOT / "Cargo.lock").write_text(lock)
    package_path.write_text(package_text)
    (ROOT / "editors/vscode/package-lock.json").write_text(package_lock_text)
    readme_path.write_text(readme)
    release_path.write_text(release_guide)


def main() -> int:
    if len(sys.argv) == 2 and sys.argv[1] == "--check":
        issues = failures()
        if issues:
            print("\n".join(issues), file=sys.stderr)
            return 1
        version, names = workspace_packages()
        print(f"Nexa toolchain versions agree at {version} ({len(names)} Cargo crates)")
        return 0
    if len(sys.argv) != 2:
        raise SystemExit("usage: python3 scripts/version.py MAJOR.MINOR.PATCH | --check")
    set_version(sys.argv[1])
    issues = failures(sys.argv[1])
    if issues:
        print("\n".join(issues), file=sys.stderr)
        return 1
    print(f"Set Nexa toolchain and VS Code extension to {sys.argv[1]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
