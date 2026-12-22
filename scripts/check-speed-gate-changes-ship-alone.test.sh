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
for file in "$limits" "$baseline" "$engine"; do
  mkdir -p "$(dirname "$file")"
  echo before > "$file"
done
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
expect fails "a looser verdict beside a package change" xtask/src/stress_benchmark/verdict/mod.rs packages/a/b.py
expect fails "a change to this check beside an engine change" scripts/check-speed-gate-changes-ship-alone.sh "$engine"
expect passes "a limit alone" "$limits"
expect passes "a limit with its baseline and the measurement it reads" "$limits" "$baseline" xtask/src/stress_benchmark/measurement/mod.rs
expect passes "an engine change alone" "$engine"
expect passes "a stress project's staging beside an engine change" xtask/src/stress_benchmark/staging/mod.rs "$engine"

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
