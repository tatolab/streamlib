#!/usr/bin/env bash
# build.sh: once the gate opens, the release unit and xtask, under the shared lock; paused while CI runs.
set -u; S=~/worktrees/scratch/tat-1166 W=~/worktrees/tat-1166-gpu-sharing; export CARGO_BUILD_JOBS=4
until [ -e ~/worktrees/scratch/tat-1095/gputime-pictures-b1.done ]; do sleep 1; done; echo "gate open $(date +%T)"
. ~/worktrees/t1091-work/bin/ci-gate.sh; exec 9>~/worktrees/t1091-work/gpu.lock
take_gpu_turn_and_lock || exit 75; echo "lock $(date +%T)"; cd $W; echo "HEAD $(git rev-parse HEAD)"; $S/prio 9>&- | tee $S/prio.txt
job() { setsid nice -n 19 "$@" 9>&- & g=$!; held=; while kill -0 $g 2>/dev/null; do if [ "$(runner_job)" != idle ]; then [ -n "$held" ] || { kill -STOP -- -$g; held=1; echo "PAUSED $(date +%T)"; }; elif [ -n "$held" ]; then kill -CONT -- -$g; held=; echo "RESUMED $(date +%T)"; fi; sleep 1; done; wait $g; }
job cargo build --release -p xtask && job cargo run --release -p xtask -- build-runtime --release --machine-directories-under-a-test-root; rc=$?
[ $rc = 0 ] && { rm -rf target/unit-1166; cp -a target/tatolab-runtime target/unit-1166; }; flock -u 9; echo "build rc=$rc $(date +%T)"; exit $rc
