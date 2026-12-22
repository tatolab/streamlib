#!/usr/bin/env bash
# build.sh <log-name> <cargo args...>: one heavy job under the GPU lock, niced, 4 jobs.
# While the CI runner has a job, a build or a gate is paused. A run on the GPU is stopped, its log put aside, and run again in full.
# A gate that was paused is run again too, so no result comes from a run that was paused or stopped.
set -u
name=$1 log=~/worktrees/logs/tat-1095-$1.log; shift
cd ${TREE:-~/worktrees/tat-1095}
. ~/worktrees/t1091-work/bin/ci-gate.sh
exec 9>~/worktrees/t1091-work/gpu.lock
export CARGO_BUILD_JOBS=4
case "$*" in *nextest*) kind=gpu ;; cargo\ clippy*|cargo\ build*|*gate.sh*) kind=gate ;; *unit-of-tree.sh*) kind=build ;; *) kind=gpu ;; esac
aside() { local n=1; while [ -e "${log%.log}-aside$n.log" ]; do n=$((n+1)); done; mv "$log" "${log%.log}-aside$n.log"; }
in_the_session() { ps -s "$1" -o pid= | tr -d ' '; }
while :; do
  take_gpu_turn_and_lock || { echo "no turn" > "$log"; exit 75; }
  paused= stopped=
  { echo "== $(date '+%F %T') $*"; echo "== HEAD $(git rev-parse HEAD) changed-files $(git status --short | wc -l) diff $(git diff HEAD | sha256sum | cut -c1-12)"
    setsid nice -n 19 "$@" 9>&- & group=$!; held=
    while kill -0 $group 2>/dev/null; do
      if [ "$(runner_job)" != idle ]; then
        if [ $kind = gpu ]; then
          stopped=1; echo "STOPPED $(date +%T) for the CI runner"; kill -TERM -- -$group 2>/dev/null
          for _ in $(seq 20); do [ -n "$(in_the_session $group)" ] || break; sleep 1; done
          for pid in $(in_the_session $group); do kill -KILL $pid 2>/dev/null; done
          break
        fi
        [ -n "$held" ] || { kill -STOP -- -$group; held=1 paused=1; echo "PAUSED $(date +%T) for the CI runner"; }
      elif [ -n "$held" ]; then kill -CONT -- -$group; held=; echo "RESUMED $(date +%T)"; fi
      sleep 1
    done
    wait $group; rc=$?
    if [ -n "$stopped" ] || { [ -n "$paused" ] && [ $kind = gate ]; }; then echo "== put aside, to be run again $(date +%T)"; else echo "== rc=$rc $(date +%T)"; fi
  } > "$log" 2>&1
  flock -u 9
  [ -n "$stopped" ] || { [ -n "$paused" ] && [ $kind = gate ]; } || exit $rc
  aside
done
