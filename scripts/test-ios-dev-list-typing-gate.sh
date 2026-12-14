#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
output_file="$(mktemp)"
trap 'rm -f "$output_file"' EXIT

"$repo_root/scripts/check-ios-dev-fastlist-typed-subset.sh" >/dev/null

set +e
"$repo_root/scripts/check-ios-dev-list-typing.sh" >"$output_file" 2>&1
status=$?
set -e

if [[ $status -ne 0 ]]; then
  cat "$output_file"
  echo "FAIL: production FastList typing gate did not pass" >&2
  exit 1
fi

if ! grep -Fq "PASS: FastList rows enter typed composition" "$output_file"; then
  cat "$output_file"
  echo "FAIL: typed FastList composition was not reported" >&2
  exit 1
fi

if ! grep -Fq "PASS: production FastList host and row composition are concrete, and unsupported rows fail closed." "$output_file"; then
  cat "$output_file"
  echo "FAIL: concrete production composition was not reported" >&2
  exit 1
fi

if grep -Fq "BLOCKED:" "$output_file"; then
  cat "$output_file"
  echo "FAIL: gate still reports a blocker after AnyView elimination" >&2
  exit 1
fi

echo "PASS: production FastList typing gate passes with typed composition and fail-closed unsupported kinds."
