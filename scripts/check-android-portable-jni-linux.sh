#!/usr/bin/env bash
# Linux host JVM smoke of the real JNI bridge + Release Rust static archive.
# Requires a JDK (not JRE), C++17 compiler and the installed Rust toolchain.
# No Android SDK, Gradle, device or emulator: this isn't an ART/device gate.
set -euo pipefail

cd "$(dirname "$0")/.."
[[ $(uname -s) == Linux ]] || { echo "Linux JNI gate requires Linux" >&2; exit 2; }
if [[ -n ${JAVA_HOME:-} ]]; then
    jdk=$JAVA_HOME
else
    jdk=$(dirname "$(dirname "$(readlink -f "$(command -v javac)")")")
fi
if [[ ! -x "$jdk/bin/java" || ! -x "$jdk/bin/javac" || ! -f "$jdk/include/linux/jni_md.h" ]]; then
    echo "Set JAVA_HOME to a Linux JDK with JNI headers" >&2
    exit 2
fi
root=$PWD
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT

# Use Cargo's reported paths for both artifacts; never select a stale build
# output by timestamp or by searching the target tree.
python3 scripts/cargo-safe.py build --locked --release -p nexa-runtime-ffi \
    --features ota-store --message-format=json >"$scratch/cargo.json"
python3 - "$scratch" <<'PY'
import json
import sys
from pathlib import Path

scratch = Path(sys.argv[1])
events = [json.loads(line) for line in (scratch / "cargo.json").read_text().splitlines()]
artifacts = [
    event for event in events
    if event.get("reason") == "compiler-artifact"
    and event["target"]["name"] == "nexa_runtime_ffi"
    and "staticlib" in event["target"]["crate_types"]
]
if len(artifacts) != 1:
    raise SystemExit("Expected one Release nexa-runtime-ffi artifact")
artifact = artifacts[0]
archives = [Path(name) for name in artifact["filenames"] if name.endswith("/libnexa_runtime_ffi.a")]
fixtures = [
    Path(event["out_dir"]) / "native_fixture.nxb"
    for event in events
    if event.get("reason") == "build-script-executed" and event["package_id"] == artifact["package_id"]
]
if len(archives) != 1 or len(fixtures) != 1 or not archives[0].is_file() or not fixtures[0].is_file():
    raise SystemExit("Missing Release runtime archive or its generated fixture")
(scratch / "archive-path").write_text(str(archives[0]))
(scratch / "fixture-path").write_text(str(fixtures[0]))
PY
archive=$(<"$scratch/archive-path")
fixture=$(<"$scratch/fixture-path")
include="$root/crates/nexa-runtime-ffi/include"
native="$root/runtime/android/portable/native"
"${CXX:-c++}" -std=c++17 -O2 -Wall -Wextra -Werror -fPIC -shared \
    -DNEXA_ENABLE_OTA_STORE=1 -Wl,--no-undefined \
    -I"$jdk/include" -I"$jdk/include/linux" -I"$include" \
    "$native/NexaPortableBindingsJni.cpp" "$native/NexaPortableUpdateStoreJni.cpp" \
    "$archive" -lpthread -ldl -lm -o "$scratch/libnexa_portable_bindings.so"
"$jdk/bin/javac" --release 17 -d "$scratch" \
    "$root/runtime/android/portable/harness/linux/NexaPortableBindings.java"
"$jdk/bin/java" -Xcheck:jni -Djava.library.path="$scratch" -cp "$scratch" dev.nexa.runtime.portable.NexaPortableBindings \
    "$fixture"
