#!/bin/bash
# Paced 1080p and 4K, then the three moving scenes, with the wait counters. No gate: measured only.
WT=~/worktrees/streamlib/tat-1082; OUT=~/worktrees/scratch/tat-1082; cd $WT || exit 1
export CARGO_TARGET_DIR=$WT/target
. ~/worktrees/t1091-work/bin/ci-gate.sh
( take_gpu_turn_and_lock || { echo STOPPED; exit 75; }
for p in virtual-set-1080p virtual-set-4k virtual-set-instanced virtual-set-50-materials-cubes-moving virtual-set-50-materials-camera-orbiting; do echo "$p started $(date +%T)"
timeout 900 $WT/target/debug/xtask stress-benchmark $p --first-frames-within-seconds 300 --out $OUT/check-$p > $OUT/check-$p.log 2>&1; echo "$p exit=$?"; done ) 9> $GPU_LOCK
echo "CHECK DONE"
