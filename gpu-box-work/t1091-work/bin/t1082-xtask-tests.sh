#!/bin/bash
WT=~/worktrees/streamlib/tat-1082-edit; cd $WT || exit 1
export CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
( flock 9; run_cpu_job cargo nextest run --no-fail-fast --locked -p xtask -E 'test(stress_benchmark)' ) 9> $GPU_LOCK > ~/worktrees/scratch/tat-1082/xtask-results.log 2>&1
echo "xtask tests exit=$? $(grep -a Summary ~/worktrees/scratch/tat-1082/xtask-results.log | sed 's/^ *//')"
