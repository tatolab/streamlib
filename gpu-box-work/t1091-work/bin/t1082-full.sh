#!/bin/bash
# TAT-1082 full checks. Usage: t1082-full.sh <before commit> <after commit>. Only packages/tatolab-scene differs between them.
BEFORE=$1; AFTER=$2; WT=~/worktrees/streamlib/tat-1082; OUT=~/worktrees/scratch/tat-1082
bash ~/worktrees/t1091-work/bin/t1082-cpu2.sh; bash ~/worktrees/t1091-work/bin/t1082-inflight.sh
cd $WT || exit 1
[ -z "$(git status --porcelain)" ] || { echo "FULL STOPPED: the checkout has changes"; exit 1; }
[ -z "$(git diff --name-only $BEFORE $AFTER | grep -v '^packages/tatolab-scene/')" ] || { echo "FULL STOPPED: more than Scene differs"; exit 1; }
git checkout -q --detach $AFTER; bash ~/worktrees/t1091-work/bin/t1082-build.sh
export CARGO_TARGET_DIR=$WT/target
nice -n 19 cargo build -p xtask > $OUT/xtask-build.log 2>&1 || { echo "FULL STOPPED: xtask build"; exit 1; }
grep -c DIAGNOSTIC -r $WT/target/tatolab-runtime/bin/tatolabd | sed 's/^/diagnostic strings in the unit (must be 0): /'
p=virtual-set-50-materials-cubes-moving; echo "FULL BENCH STARTS"
bash ~/worktrees/t1091-work/bin/t1082-ab.sh full $BEFORE $AFTER 3 packages/tatolab-scene
. ~/worktrees/t1091-work/bin/ci-gate.sh
( take_gpu_turn_and_lock || { echo "FULL STOPPED: no turn"; exit 75; }
timeout 7200 $WT/target/debug/xtask stress-benchmark all --runs 3 --unpaced --first-frames-within-seconds 300 --compare-against tests/project-on-runtime/stress-projects/rig-baseline-of-main.json --write-baseline $OUT/new-baseline-of-main.json --baseline-label main --reason PLACEHOLDER --out $OUT/full-all > $OUT/full-all.log 2>&1; echo "bench all exit=$? $(date +%T)" ) 9> $GPU_LOCK
echo "FULL BENCH DONE"
bash ~/worktrees/t1091-work/bin/verify.sh $WT 1 yes
echo "FULL DONE"
