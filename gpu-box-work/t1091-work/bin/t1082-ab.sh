#!/bin/bash
# Moving cubes, alternating before and after. Usage: t1082-ab.sh <label> <before commit> <after commit> <pairs> <path...> : only the paths switch.
L=$1; BEFORE=$2; AFTER=$3; N=$4; shift 4
WT=~/worktrees/streamlib/tat-1082; OUT=~/worktrees/scratch/tat-1082; cd $WT || exit 1; p=virtual-set-50-materials-cubes-moving
[ -z "$(git status --porcelain)" ] || { echo "AB STOPPED: the checkout has changes"; exit 1; }
git checkout -q --detach $AFTER
export CARGO_TARGET_DIR=$WT/target
. ~/worktrees/t1091-work/bin/ci-gate.sh
( take_gpu_turn_and_lock || { echo "AB STOPPED: no turn"; exit 75; }
for i in $(seq $N); do for side in before after; do
[ $side = before ] && c=$BEFORE || c=$AFTER
git checkout -q $c -- "$@"
nvidia-smi --query-gpu=timestamp,clocks.gr,clocks.mem,pstate --format=csv,noheader,nounits -lms 500 > $OUT/$L-$side-$i.clocks & S=$!
timeout 900 $WT/target/debug/xtask stress-benchmark $p --first-frames-within-seconds 300 --out $OUT/$L-$side-$i-$p > $OUT/$L-$side-$i-$p.log 2>&1; echo "$L $side $i exit=$? $(date +%T)"
kill $S; wait $S 2>/dev/null
done; done ) 9> $GPU_LOCK
git checkout -q $AFTER -- "$@"; git status --short; echo "AB DONE"
