#!/usr/bin/env python3
"""Fail when a pure AOT release package contains Nexa execution runtimes."""

from __future__ import annotations

import re
import plistlib
import sys
import zipfile
from pathlib import Path


AOT_FORBIDDEN_MARKERS = (
    b"NexaDevRuntime",
    b"NexaDevRenderer",
    b"NexaDevServer",
    b"nexa_dev_runtime",
    b"nexa.dev.runtime",
    b"dev.nexa.runtime.portable",
    b"dev/nexa/runtime/portable",
    b"NexaPortableNodeHost",
    b"NexaPortableBindings",
    b"NexaRuntimeProgramInfo",
    b"NexaVmResult",
    b"nexa_runtime_",
    b"NexaUpdateClient",
    b"NexaUpdates",
    b"NexaOTAUpdater",
    b"nexa_updates",
    b"NXB\0",
    b"NXOTA\0\x01\0",
)

OTA_FORBIDDEN_MARKERS = (
    b"NexaDevRuntime",
    b"NexaDevRenderer",
    b"NexaDevServer",
    b"NexaDevPluginBridge",
    b"nexa_dev_runtime",
    b"nexa.dev.runtime",
    b"dev.nexa.runtime.dev",
    b"dev/nexa/runtime/dev",
)

FORBIDDEN_PATH_SUFFIXES = (".nxb", ".nxota")
FORBIDDEN_PATH_SEGMENTS = ("/dev/nexa/runtime/portable/",)
FORBIDDEN_PATH_NAMES = (
    "NexaDevValueCodec.swift",
    "NexaDevSchema.swift",
    "NexaDevProgramFrame.swift",
    "NexaDevProtocol.swift",
    "NexaDevProgram.swift",
    "NexaDevState.swift",
    "NexaDevClasses.swift",
    "NexaDevActions.swift",
    "NexaDevNavigation.swift",
    "NexaDevNativeApis.swift",
    "NexaDevOverlay.swift",
    "NexaDevRenderer.swift",
    "NexaDevRuntime.swift",
    "NexaDevValueCodec.kt",
    "NexaDevSchema.kt",
    "NexaDevProgramFrame.kt",
    "NexaDevProtocol.kt",
    "NexaDevPatch.kt",
    "NexaDevState.kt",
    "NexaDevStateSlots.kt",
    "NexaDevActions.kt",
    "NexaDevNavigation.kt",
    "NexaDevNativeApis.kt",
    "NexaDevOverlay.kt",
    "NexaDevRenderer.kt",
    "NexaDevRuntime.kt",
    "NexaFastListReorder.kt",
    "NexaFastListSwipe.kt",
    "NexaPortableNodeHost.swift",
    "NexaPortableNodeHost.kt",
    "NexaPortableAsync.swift",
    "NexaPortableAsyncWire.kt",
    "NexaPortableBindingState.kt",
    "NexaPortableBindingStore.swift",
    "NexaPortableFastList.swift",
    "NexaPortableFastList.kt",
    "NexaPortableNativePrimitives.swift",
    "NexaPortableNativePrimitives.kt",
    "NexaPortableNode.swift",
    "NexaPortableNode.kt",
    "NexaPortableProgramDecoder.swift",
    "NexaPortableProgramDecoder.kt",
    "NexaPortableRuntime.swift",
    "NexaPortableRuntime.kt",
    "NexaPortableRuntimeSession.swift",
    "NexaPortableRuntimeSession.kt",
    "NexaPortableRuntimeBootstrap.swift",
    "NexaPortableAppBootstrap.kt",
    "NexaPortableBindings.swift",
    "NexaPortableBindings.kt",
    "NexaPortableBindingsJni.cpp",
    "NexaUpdateClient.swift",
    "NexaUpdateClient.kt",
    "libnexa_runtime_ffi.a",
    "libnexa_runtime_ffi.so",
    "libnexa_runtime_ffi.dylib",
    "libnexa_vm.a",
    "libnexa_vm.so",
    "libnexa_vm.dylib",
    "libnexa_updates.a",
    "libnexa_updates.so",
    "libnexa_updates.dylib",
    "nexa_runtime_ffi.h",
)

OTA_FORBIDDEN_PATH_NAMES = tuple(
    name
    for name in FORBIDDEN_PATH_NAMES
    if name.startswith("NexaDev") or name.startswith("NexaFastList")
) + ("NexaDevPluginBridge.swift", "NexaDevPluginBridge.kt")

OTA_RUNTIME_SYMBOLS = (
    b"nexa_runtime_load_program_at_revision_v1",
    b"nexa_update_store_open_v1",
)
ANDROID_BASELINE_PATHS = (
    "base/assets/nexa-baseline.nxb",
    "assets/nexa-baseline.nxb",
)
ANDROID_RUNTIME_LIBRARY = "libnexa_portable_bindings.so"
ANDROID_STORE_WRAPPER_MARKER = b"NexaPortableUpdateStore"
IOS_BASELINE_CATALOG_MARKERS = (b"NexaBaseline", b"NXB\0")

# `AnyView` is a SwiftUI source construct, not an artifact-wide byte marker:
# scanning every AAB/IPA byte would also reject app strings and unrelated
# platform payloads. Runtime packages are checked for VM/OTA markers above;
# generated Swift source trees are checked for actual AnyView construction.
ANYVIEW_CONSTRUCTION = re.compile(rb"\bAnyView\s*\(")


def contents(path: Path):
    if path.is_dir():
        for child in path.rglob("*"):
            if child.is_file():
                yield child.relative_to(path).as_posix(), child.read_bytes()
        return
    if zipfile.is_zipfile(path):
        with zipfile.ZipFile(path) as archive:
            for name in archive.namelist():
                if not name.endswith("/"):
                    yield name, archive.read(name)
        return
    raise ValueError(f"unsupported or missing release artifact: {path}")


def forbidden_path_markers(name: str) -> list[str]:
    normalized = name.replace("\\", "/")
    leaf = normalized.rsplit("/", 1)[-1]
    matches = []
    if normalized.lower().endswith(FORBIDDEN_PATH_SUFFIXES):
        matches.append("portable program/update asset path")
    normalized_path = f"/{normalized.lower().lstrip('/')}"
    if any(segment in normalized_path for segment in FORBIDDEN_PATH_SEGMENTS):
        matches.append("portable runtime package path")
    if leaf in FORBIDDEN_PATH_NAMES:
        matches.append(leaf)
    return matches


def ota_forbidden_path_markers(name: str) -> list[str]:
    normalized = name.replace("\\", "/")
    leaf = normalized.rsplit("/", 1)[-1]
    return [leaf] if leaf in OTA_FORBIDDEN_PATH_NAMES else []


def is_macho(data: bytes) -> bool:
    # 32/64-bit, little/big-endian Mach-O and universal binaries.
    return data[:4] in {
        b"\xfe\xed\xfa\xce",
        b"\xce\xfa\xed\xfe",
        b"\xfe\xed\xfa\xcf",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
        b"\xbe\xba\xfe\xca",
        b"\xca\xfe\xba\xbf",
        b"\xbf\xba\xfe\xca",
    }


def verify_ota_package(entries: list[tuple[str, bytes]]) -> list[str]:
    """Check package structure and payloads, not just artifact filenames."""
    by_name = {name.replace("\\", "/"): data for name, data in entries}
    failures: list[str] = []

    android_manifest_names = {
        "base/manifest/AndroidManifest.xml",
        "AndroidManifest.xml",
    }
    android_manifest = any(
        name in by_name and bool(by_name[name]) for name in android_manifest_names
    )
    if android_manifest:
        baseline = next(
            (
                by_name[path]
                for path in ANDROID_BASELINE_PATHS
                if path in by_name and by_name[path].startswith(b"NXB\0")
            ),
            None,
        )
        if baseline is None:
            failures.append("Android package has no valid embedded .nxb baseline")

        dex_has_store = any(
            name.startswith("base/dex/") or name.startswith("dex/")
            for name in by_name
        ) and any(
            name.endswith(".dex") and ANDROID_STORE_WRAPPER_MARKER in data
            for name, data in entries
        )
        if not dex_has_store:
            failures.append("Android package has no compiled portable update-store wrapper")

        runtime_libraries = [
            data
            for name, data in entries
            if name.replace("\\", "/").endswith("/" + ANDROID_RUNTIME_LIBRARY)
        ]
        if not runtime_libraries:
            failures.append("Android package has no portable Rust runtime library")
        elif not any(
            data.startswith(b"\x7fELF")
            and all(symbol in data for symbol in OTA_RUNTIME_SYMBOLS)
            for data in runtime_libraries
        ):
            failures.append("Android runtime library is not ELF or lacks VM/update-store ABI symbols")

    ios_apps: list[tuple[str, bytes, dict[str, object]]] = []
    for name, data in entries:
        normalized = name.replace("\\", "/")
        if normalized.rsplit("/", 1)[-1] != "Info.plist":
            continue
        try:
            plist = plistlib.loads(data)
        except (plistlib.InvalidFileException, ValueError, TypeError):
            continue
        if not isinstance(plist, dict):
            continue
        executable = plist.get("CFBundleExecutable")
        bundle_id = plist.get("CFBundleIdentifier")
        if isinstance(executable, str) and executable and "/" not in executable and isinstance(bundle_id, str) and bundle_id:
            app_directory = normalized.rsplit("/", 1)[0] if "/" in normalized else ""
            ios_apps.append((app_directory, data, plist))

    ios_app_verified = False
    for app_directory, _plist_data, plist in ios_apps:
        executable_name = plist["CFBundleExecutable"]
        executable_path = f"{app_directory}/{executable_name}" if app_directory else executable_name
        asset_catalog_path = f"{app_directory}/Assets.car" if app_directory else "Assets.car"
        executable = by_name.get(executable_path)
        asset_catalog = by_name.get(asset_catalog_path)
        if executable is None or asset_catalog is None:
            continue
        if not is_macho(executable):
            continue
        if not all(marker in asset_catalog for marker in IOS_BASELINE_CATALOG_MARKERS):
            continue
        if not all(symbol in executable for symbol in OTA_RUNTIME_SYMBOLS):
            continue
        if b"NexaUpdateStoreClient" not in executable:
            continue
        ios_app_verified = True
        break

    if not android_manifest and not ios_apps:
        failures.append("artifact is neither an Android package nor an iOS app/archive")
    if ios_apps and not ios_app_verified and not android_manifest:
        failures.append(
            "iOS app has no Mach-O executable, embedded .nxb asset catalog, and VM/update-store ABI"
        )
    return failures


def parse_arguments(arguments: list[str]) -> tuple[str, list[str]]:
    mode = "aot"
    paths: list[str] = []
    index = 0
    while index < len(arguments):
        argument = arguments[index]
        if argument in ("-h", "--help"):
            print("usage: verify-release-artifacts.py [--mode aot|ota] <archive-or-package>...")
            raise SystemExit(0)
        if argument == "--mode":
            index += 1
            if index >= len(arguments) or arguments[index] not in ("aot", "ota"):
                raise ValueError("--mode must be aot or ota")
            mode = arguments[index]
        elif argument.startswith("--mode="):
            mode = argument.partition("=")[2]
            if mode not in ("aot", "ota"):
                raise ValueError("--mode must be aot or ota")
        elif argument.startswith("-"):
            raise ValueError(f"unknown option: {argument}")
        else:
            paths.append(argument)
        index += 1
    return mode, paths


def main(arguments: list[str]) -> int:
    try:
        mode, artifact_arguments = parse_arguments(arguments)
    except ValueError as error:
        print(f"{error}\nusage: verify-release-artifacts.py [--mode aot|ota] <archive-or-package>...", file=sys.stderr)
        return 2
    if not artifact_arguments:
        print("usage: verify-release-artifacts.py [--mode aot|ota] <archive-or-package>...", file=sys.stderr)
        return 2
    failures = []
    for argument in artifact_arguments:
        artifact = Path(argument)
        try:
            matches = []
            entries = list(contents(artifact))
            for name, data in entries:
                markers = AOT_FORBIDDEN_MARKERS if mode == "aot" else OTA_FORBIDDEN_MARKERS
                matches.extend(
                    (name, marker.decode("ascii"))
                    for marker in markers
                    if marker in data
                )
                path_matches = (
                    forbidden_path_markers(name)
                    if mode == "aot"
                    else ota_forbidden_path_markers(name)
                )
                matches.extend((name, marker) for marker in path_matches)
                if name.lower().endswith(".swift") and ANYVIEW_CONSTRUCTION.search(data):
                    matches.append((name, "AnyView construction in Swift source"))
            if mode == "ota":
                matches.extend((str(artifact), marker) for marker in verify_ota_package(entries))
        except (OSError, ValueError, zipfile.BadZipFile) as error:
            print(f"{artifact}: {error}", file=sys.stderr)
            return 2
        if matches:
            failures.extend(f"{artifact}!{name}: found {marker}" for name, marker in matches)
    if failures:
        if mode == "aot":
            heading = "Nexa VM/OTA/DevRuntime payload or AnyView source construction found in pure AOT release artifacts:"
        else:
            heading = "Nexa DevRuntime payload, AnyView source construction, or invalid OTA release artifact found:"
        print(heading, file=sys.stderr)
        print("\n".join(failures), file=sys.stderr)
        return 1
    if mode == "aot":
        print(f"verified {len(artifact_arguments)} pure AOT release artifact(s): no VM, OTA, or DevRuntime markers or Swift AnyView constructions found")
    else:
        print(f"verified {len(artifact_arguments)} OTA release artifact(s): baseline, VM/update store ABI present; no DevRuntime or Swift AnyView constructions found")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
