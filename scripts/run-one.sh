#!/usr/bin/env bash
# Run one explicitly invoked validator test. Cargo succeeds when a name matches
# nothing, so require that exactly one test ran and passed.
set -euo pipefail
cd "$(dirname "$0")/.."
name=${1:?Usage: run-one.sh TEST_NAME}
output=$(cargo test -p platform-web --features ssr --locked --lib "$name" -- --ignored --nocapture 2>&1) && status=0 || status=$?
printf '%s\n' "$output"
[[ $status -eq 0 ]] || exit "$status"
grep -q '^test result: ok\. 1 passed; 0 failed' <<<"$output" ||
    { echo "Expected exactly one test named $name to run." >&2; exit 1; }
