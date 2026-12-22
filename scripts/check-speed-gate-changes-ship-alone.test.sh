#!/usr/bin/env bash
# Tests check-speed-gate-changes-ship-alone.sh over commits in a repository of its own.
set -euo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-speed-gate-changes-ship-alone.sh"
repository="$(mktemp -d)"
trap 'rm -rf "$repository"' EXIT
cd "$repository"
git init -q
git config user.name test
git config user.email test@example.invalid

limits=xtask/src/stress_benchmark/speed_gate_metric/mod.rs
baseline=tests/project-on-runtime/stress-projects/rig-baseline-of-main.json
engine=runtime/streamlib-engine/src/lib.rs
workflow=.github/workflows/examples-on-the-gpu-rig.yml
for file in "$limits" "$baseline" "$engine" "$workflow"; do
  mkdir -p "$(dirname "$file")"
  echo before > "$file"
done
# the_workflow <what the examples job runs> <what the gate's job runs>
the_workflow() {
  printf 'on:\n  push:\n\njobs:\n  every-example-plays:\n    run: %s\n\n  stress-benchmark:\n    run: %s\n' "$1" "$2"
}
the_workflow before before > "$workflow"
git add -A
git commit -qm base
base="$(git rev-parse HEAD)"

failures=0
# expect <passes|fails> <what the pull request does> <file>...
expect() {
  local expected="$1" what="$2" outcome=passes
  shift 2
  git checkout -q --detach "$base"
  for file in "$@"; do
    mkdir -p "$(dirname "$file")"
    echo after > "$file"
  done
  git add -A
  git commit -qm "$what"
  bash "$script" "$base" > /dev/null 2>&1 || outcome=fails
  if [ "$outcome" = "$expected" ]; then
    echo "ok: $what $outcome"
  else
    echo "FAILED: $what $outcome, expected $expected" >&2
    failures=$((failures + 1))
  fi
}

expect fails "a loosened limit beside a slowdown in the engine" "$limits" "$engine"
expect fails "a baseline taken again beside an engine change" "$baseline" "$engine"
expect fails "a lower bar for a shared GPU beside an engine change" xtask/src/stress_benchmark/gpu_sharing/mod.rs "$engine"
expect fails "a verdict that no longer fails the run beside an engine change" xtask/src/stress_benchmark/mod.rs "$engine"
expect fails "a looser verdict beside a package change" xtask/src/stress_benchmark/verdict/mod.rs packages/a/b.py
expect fails "a change to this check beside an engine change" scripts/check-speed-gate-changes-ship-alone.sh "$engine"
expect passes "a limit alone" "$limits"
expect passes "a limit with its baseline and the measurement it reads" "$limits" "$baseline" xtask/src/stress_benchmark/measurement/mod.rs
expect passes "an engine change alone" "$engine"
expect passes "a stress project's staging beside an engine change" xtask/src/stress_benchmark/staging/mod.rs "$engine"

# expect_of_the_workflow <passes|fails> <what the pull request does> <the examples job> <the gate's job>
expect_of_the_workflow() {
  git checkout -q --detach "$base"
  the_workflow "$3" "$4" > "$workflow"
  echo after > "$engine"
  git commit -qam "$2"
  local outcome=passes
  bash "$script" "$base" > /dev/null 2>&1 || outcome=fails
  if [ "$outcome" = "$1" ]; then
    echo "ok: $2 $outcome"
  else
    echo "FAILED: $2 $outcome, expected $1" >&2
    failures=$((failures + 1))
  fi
}
expect_of_the_workflow passes "a change to the examples job beside an engine change" after before
expect_of_the_workflow fails "a change to the gate's job beside an engine change" before after

# expect_of_an_edit <passes|fails> <what the pull request does> <the sed script that does it>
expect_of_an_edit() {
  git checkout -q --detach "$base"
  sed -i "$3" "$workflow"
  echo after > "$engine"
  git commit -qam "$2"
  local outcome=passes
  bash "$script" "$base" > /dev/null 2>&1 || outcome=fails
  if [ "$outcome" = "$1" ]; then
    echo "ok: $2 $outcome"
  else
    echo "FAILED: $2 $outcome, expected $1" >&2
    failures=$((failures + 1))
  fi
}
expect_of_an_edit passes "a comment in the gate's job beside an engine change" 's/^  stress-benchmark:$/&\n    # why it runs/'
expect_of_an_edit fails "another name for the gate's job beside an engine change" 's/^  stress-benchmark:$/  speed:/'

git checkout -q --detach "$base"
mkdir -p elsewhere
git mv "$limits" elsewhere/mod.rs
echo after > "$engine"
git add -A
git commit -qm renamed
if bash "$script" "$base" > /dev/null 2>&1; then
  echo "FAILED: limits moved away beside an engine change passed" >&2
  failures=$((failures + 1))
else
  echo "ok: limits moved away beside an engine change fails"
fi

exit "$((failures > 0))"
