#!/bin/bash
# Moving cubes again for main's baseline, on a GPU no CI job shares.
WT=~/worktrees/streamlib/tat-1082; O=~/worktrees/scratch/tat-1082
until grep -qE "FULL DONE|FULL STOPPED" ~/worktrees/logs/tat-1082-full.log; do sleep 5; done
cd $WT || exit 1; export CARGO_TARGET_DIR=$WT/target; . ~/worktrees/t1091-work/bin/ci-gate.sh
bash ~/worktrees/t1091-work/bin/t1082-build.sh; nice -n 19 cargo build -q -p xtask; git status --short; git rev-parse --short HEAD
( take_gpu_turn_and_lock || exit 75
timeout 1800 $WT/target/debug/xtask stress-benchmark virtual-set-50-materials-cubes-moving --runs 3 --first-frames-within-seconds 300 --write-baseline $O/new-baseline-cubes.json --baseline-label main --reason PLACEHOLDER --out $O/cubes-again > $O/cubes-again.log 2>&1; echo "cubes again exit=$?"; runner_job ) 9> $GPU_LOCK
echo "CUBES DONE"
