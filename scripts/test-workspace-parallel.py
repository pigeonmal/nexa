#!/usr/bin/env python3
"""Run fast local or full workspace tests in a bounded parallel pool."""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path
from time import perf_counter


ROOT = Path(__file__).resolve().parents[1]
TEST_RESULT = re.compile(
    r"test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored"
)
# Start the measured long suites first so they can run alongside shorter ones.
LONG_SUITES = (
    "native_examples",
    "native_plugin_build",
    "native_ui_hotpaths",
    "ios_cpp_map_adapters",
    "native_swift_ui_quality",
    "ui_property_classification",
)
FAST_SKIP_PATTERNS = {
    # Keep focused generation and compiler-contract tests in the fast tier.
    # Defer broad target matrices and tests that launch native toolchains.
    "native_examples": (
        "shared_navigation_aot_hosts_compile_when_native_toolchains_are_available",
        "animations_and_segmented_control_aot_hosts_compile_when_native_toolchains_are_available",
        "animations_and_segmented_control_dev_runtime_hosts_compile_when_native_toolchains_are_available",
        "imported_websocket_screen_generates_a_hot_reloadable_plugin_bridge",
        "generated_ios_example_hosts_build_with_xcode_when_available",
        "generated_android_example_hosts_build_with_gradle_when_available",
        "permission_access_states_generate_buildable_ios_and_android_hosts",
        "generated_android_file_api_example_compiles_when_native_builds_are_enabled",
        "generated_network_cache_policy_aot_and_dev_hosts_compile_when_native_toolchains_are_available",
    ),
    "native_plugin_build": (
        "generated_typed_error_contracts_typecheck_with_swift_when_available",
        "generated_kotlin_contracts_typecheck_with_kotlinc_when_available",
        "generated_cpp_contracts_compile_with_a_typed_native_implementation_when_clang_is_available",
        "generated_video_plugin_builds_for_ios_when_xcode_is_available",
        "generated_network_certificate_pinning_compiles_for_ios_when_xcode_is_available",
        "generated_android_pin_decoder_validates_spki_hex_when_kotlinc_is_available",
        "video_player_ios_instances_run_independently_in_a_headless_swift_smoke_test",
        "generated_video_plugin_builds_for_android_when_gradle_and_sdk_are_available",
        "declared_cpp_sources_are_compiled_by_generated_ios_project_when_xcode_is_available",
        "generated_android_cpp_plugin_uses_jni_adapters_and_compiles_with_ndk_when_available",
        "generated_cpp_native_classes_import_as_owned_swift_references_when_available",
        "generated_ios_cpp_adapters_typecheck_primitive_nullable_and_collection_matrix_when_swift_is_available",
        "generated_android_cpp_adapters_roundtrip_primitive_nullable_and_collection_matrix_when_toolchains_are_available",
        "generated_projects_integrate_plugin_services_and_ios_entitlements",
    ),
    "native_ui_hotpaths": (
        "native_ui_hotpaths_execute_when_toolchains_are_available",
        "text_reveal_preserves_pixels_and_disposes_clock_when_simulator_is_available",
        "marquee_metrics_preserve_behavior_on_android_art_when_available",
        "section_headers_follow_uikit_lifecycles_when_simulator_is_available",
        "marquee_disposal_is_terminal_when_simulator_is_available",
        "response_limits_cancel_native_transfers_before_buffering_oversized_bodies",
        "image_thumbnails_decode_off_main_actor_without_pixel_regressions",
    ),
    "native_swift_ui_quality": (
        "aot_ui_primitives_compile_in_swift_6_release_mode_without_warnings",
        "native_image_transport_and_sectioned_swipe_bindings_compile_without_warnings",
        "standalone_masonry_uses_a_native_layout_and_scroll_references",
    ),
    "ios_cpp_map_adapters": (
        "generated_ios_cpp_adapters_typecheck_maps_and_async_methods_when_swift_is_available",
    ),
    "ui_property_classification": (
        "stable_properties_lower_and_emit_typed_value_expressions",
    ),
}


def positive_int(value: str) -> int:
    parsed = int(value)
    if parsed < 1:
        raise argparse.ArgumentTypeError("must be a positive integer")
    return parsed


def collect_artifacts(command: list[str], env: dict[str, str]):
    build = subprocess.run(
        command,
        cwd=ROOT,
        env=env,
        stdout=subprocess.PIPE,
        text=True,
        check=False,
    )
    if build.returncode:
        for line in build.stdout.splitlines():
            print(line)
        return build.returncode, [], {}

    tests: list[dict[str, object]] = []
    binaries: dict[str, dict[str, str]] = {}
    seen_tests: set[str] = set()
    for line in build.stdout.splitlines():
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            if line:
                print(line)
            continue

        if event.get("reason") != "compiler-artifact" or not event.get("executable"):
            continue
        target = event.get("target", {})
        package_id = event.get("package_id")
        if target.get("test") and event.get("profile", {}).get("test"):
            executable = event["executable"]
            if executable not in seen_tests:
                tests.append(event)
                seen_tests.add(executable)
        elif "bin" in target.get("kind", ()) and not event["profile"]["test"]:
            binaries.setdefault(package_id, {})[target["name"]] = event["executable"]

    if not tests:
        print("Cargo produced no workspace test executables", file=sys.stderr)
        return 1, [], {}
    return 0, tests, binaries


def run_test_binary(
    event: dict[str, object],
    binaries: dict[str, dict[str, str]],
    base_env: dict[str, str],
    test_threads: int,
    skip_patterns: tuple[str, ...],
):
    started = perf_counter()
    manifest_path = Path(event["manifest_path"])
    package_dir = manifest_path.parent
    env = base_env.copy()
    env["CARGO_MANIFEST_DIR"] = str(package_dir)
    for name, executable in binaries.get(event["package_id"], {}).items():
        env[f"CARGO_BIN_EXE_{name}"] = executable

    try:
        test_command = [
            event["executable"],
            f"--test-threads={test_threads}",
            "--quiet",
        ]
        for pattern in skip_patterns:
            test_command.extend(("--skip", pattern))
        result = subprocess.run(
            test_command,
            cwd=package_dir,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            check=False,
        )
    except OSError as error:
        return event["target"]["name"], 1, None, str(error), perf_counter() - started

    summary = TEST_RESULT.search(result.stdout)
    if result.returncode or not summary:
        return (
            event["target"]["name"],
            result.returncode or 1,
            None,
            result.stdout,
            perf_counter() - started,
        )
    counts = tuple(int(value) for value in summary.groups()[1:])
    return event["target"]["name"], 0, counts, "", perf_counter() - started


def main() -> int:
    cpu_count = os.cpu_count() or 1
    default_jobs = min(5, max(1, cpu_count // 2))

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--jobs",
        type=positive_int,
        default=default_jobs,
        help=f"test binaries to run at once (default: {default_jobs})",
    )
    parser.add_argument(
        "--test-threads",
        type=positive_int,
        default=None,
        help="libtest threads per binary (default: tier dependent)",
    )
    parser.add_argument(
        "--tier",
        choices=("fast", "full"),
        default="fast",
        help="fast defers named high-cost native/cross-target tests; full runs every test (default: fast)",
    )
    parser.add_argument(
        "--locked",
        action="store_true",
        help="pass --locked to Cargo build and doctest commands",
    )
    args = parser.parse_args()
    if args.test_threads is None:
        args.test_threads = (
            min(4, max(1, cpu_count // 2))
            if args.tier == "fast"
            else min(2, max(1, cpu_count // default_jobs))
        )

    cargo_flags = ["--locked"] if args.locked else []
    build_command = [
        sys.executable,
        str(ROOT / "scripts" / "cargo-safe.py"),
        "test",
        "--workspace",
        "--no-run",
        "--message-format=json-render-diagnostics",
        *cargo_flags,
    ]
    env = os.environ.copy()
    build_status, tests, binaries = collect_artifacts(build_command, env)
    if build_status:
        return build_status

    target_value = env.get("CARGO_TARGET_DIR", "target")
    target_dir = Path(target_value)
    if not target_dir.is_absolute():
        target_dir = ROOT / target_dir
    target_dir = target_dir.resolve()

    temp_dir = target_dir / "tmp"
    temp_dir.mkdir(parents=True, exist_ok=True)
    base_env = env.copy()
    base_env["CARGO_TARGET_DIR"] = str(target_dir)
    base_env["CARGO_TARGET_TMPDIR"] = str(temp_dir)

    executable_dirs = {str(Path(event["executable"]).parent) for event in tests}
    profile_dirs = {str(Path(path).parent) for paths in binaries.values() for path in paths.values()}
    search_dirs = sorted(executable_dirs | profile_dirs)
    if os.name == "posix":
        library_path = "DYLD_FALLBACK_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH"
        old_path = base_env.get(library_path)
        if old_path:
            search_dirs.append(old_path)
        base_env[library_path] = os.pathsep.join(search_dirs)

    jobs = min(args.jobs, len(tests))
    skipped_patterns = FAST_SKIP_PATTERNS if args.tier == "fast" else {}
    deferred = sum(len(patterns) for patterns in skipped_patterns.values())
    print(
        f"Running {len(tests)} Cargo test binaries in {args.tier} tier with "
        f"{jobs} binary workers and {args.test_threads} test threads each"
        + (f"; deferring {deferred} named native integration tests" if deferred else ""),
        flush=True,
    )

    passed = failed = ignored = 0
    failures: list[tuple[str, str]] = []
    priority = {name: index for index, name in enumerate(LONG_SUITES)}
    tests.sort(key=lambda event: priority.get(event["target"]["name"], len(priority)))
    tests_started = perf_counter()
    docs_command = [
        sys.executable,
        str(ROOT / "scripts" / "cargo-safe.py"),
        "test",
        "--workspace",
        "--doc",
        *cargo_flags,
    ]
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        futures = [
            pool.submit(
                run_test_binary,
                event,
                binaries,
                base_env,
                args.test_threads,
                skipped_patterns.get(event["target"]["name"], ()),
            )
            for event in tests
        ]
        for future in as_completed(futures):
            name, exit_code, counts, output, duration = future.result()
            if exit_code or counts is None:
                failures.append((name, output))
                continue
            binary_passed, binary_failed, binary_ignored = counts
            passed += binary_passed
            failed += binary_failed
            ignored += binary_ignored
            print(
                f"PASS {name}: {binary_passed} passed, {binary_ignored} ignored "
                f"in {duration:.2f} s",
                flush=True,
            )

    print(
        f"Rust test binaries: {passed} passed, {failed} failed, {ignored} ignored",
        flush=True,
    )
    for name, output in failures:
        print(f"\nFAILED {name}\n{output}", file=sys.stderr)

    # Doctests invoke Cargo and may trigger target cleanup. Run them after all
    # binaries have exited so cleanup cannot remove files under active tests.
    docs = subprocess.run(
        docs_command,
        cwd=ROOT,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        check=False,
    )
    print(docs.stdout, end="", flush=True)
    print(f"Test execution including doctests: {perf_counter() - tests_started:.2f} s")
    return 1 if failures or failed or docs.returncode else 0


if __name__ == "__main__":
    raise SystemExit(main())
