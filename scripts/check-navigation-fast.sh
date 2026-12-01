#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/nexa-verification-target}"

cargo test -p nexa-compiler --test navigation_semantics --test action_parity_gate
cargo test -p nexa-backend-kotlin renders_bounded_pop_and_graph_safe_root_reset_commands
cargo test -p nexa-cli --lib dev_android_projects_ship_runtime_logic_with_its_jvm_tests

if [[ -n "${NEXA_ANDROID_TEST_PROJECT:-}" ]]; then
  android_project="$NEXA_ANDROID_TEST_PROJECT"
  if [[ -d "$android_project/android" ]]; then
    android_project="$android_project/android"
  fi
  (
    cd "$android_project"
    ./gradlew :app:testDebugUnitTest \
      --tests '*NexaDevNavigationTest' \
      --tests '*NexaBottomSheetTest'
  )
else
  echo "Android DevRuntime tests skipped; set NEXA_ANDROID_TEST_PROJECT to an existing generated app (for example, the parity app)." >&2
fi
