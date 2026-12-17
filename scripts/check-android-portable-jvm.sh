#!/usr/bin/env bash
# macOS host JVM gate. No Android device, ADB, or native Android build.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
jdk="${JAVA_HOME:-$(/usr/libexec/java_home)}"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
if [[ $target_dir != /* ]]; then target_dir="$root/$target_dir"; fi
python3 scripts/cargo-safe.py build --locked -p nexa-runtime-ffi
python3 scripts/cargo-safe.py run --quiet --locked -p nexa-compiler --example emit_portable_fixture -- \
    runtime/ios/portable/harness/NexaPortableReturnFixture.nx "$scratch/return.nxb" - 10
# The Swift decoder gate generates these same ABI-13 bytes from this source.
python3 scripts/cargo-safe.py run --quiet --locked -p nexa-compiler --example emit_portable_fixture -- \
    crates/nexa-compiler/tests/fixtures/portable-navigation-label-abi13.nx "$scratch/navigation-label.nxb" - 13
lib="$target_dir/debug/libnexa_runtime_ffi.a"
include="$root/crates/nexa-runtime-ffi/include"
native="$root/runtime/android/portable/native"
clang++ -std=c++17 -Wall -Wextra -Werror -I"$jdk/include" -I"$jdk/include/darwin" -I"$include" \
    -dynamiclib "$native/NexaPortableBindingsJni.cpp" "$lib" -framework Security -framework SystemConfiguration \
    -framework CoreFoundation -o "$scratch/libnexa_portable_bindings.dylib"
project="$scratch/project"
rsync -a --exclude build --exclude .gradle --exclude .cxx runtime/android/portable/build-fixture/ "$project/"
cp runtime/android/portable/*.kt "$project/app/src/main/java/dev/nexa/runtime/portable/"
cp runtime/android/portable/harness/*.kt "$project/app/src/test/java/dev/nexa/runtime/portable/"
cd "$project"
cat >>app/build.gradle.kts <<KOTLIN

tasks.withType<Test>().configureEach {
    systemProperty("java.library.path", "$scratch")
    systemProperty("nexa.fixture", "$scratch/return.nxb")
    systemProperty("nexa.navigationLabelFixture", "$scratch/navigation-label.nxb")
}
KOTLIN
./gradlew --no-daemon -PnexaFfiInclude="$include" -PnexaFfiLib="$lib" \
    -PnexaPortableCmake="$native/CMakeLists.txt" :app:testDebugUnitTest
grep -h -o 'tests="[0-9]*"' app/build/test-results/testDebugUnitTest/*.xml | awk -F'"' '{s+=$2} END {print s " JVM tests"}'
