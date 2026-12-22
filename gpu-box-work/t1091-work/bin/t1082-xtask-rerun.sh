#!/bin/bash
# The benchmark's and wire types' tests again, once the other suites are done. CPU only.
WT=~/worktrees/streamlib/tat-1082-edit; OUT=~/worktrees/scratch/tat-1082; cd $WT || exit 1
export CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
until grep -q "COUNTER DONE" ~/worktrees/logs/tat-1082-counter.log; do sleep 2; done
( flock 9; run_cpu_job cargo nextest run --locked -p streamlib-ipc-types -p xtask ) 9> $GPU_LOCK > $OUT/c-xtask-rerun.log 2>&1
echo "rerun: wire-and-xtask exit=$? $(grep -a Summary $OUT/c-xtask-rerun.log | sed 's/^ *//')"
grep -aE "^error|FAIL \[" $OUT/c-xtask-rerun.log | sort -u | head -8
echo "RERUN DONE"
