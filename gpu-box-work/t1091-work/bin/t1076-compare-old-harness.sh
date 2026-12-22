#!/bin/bash
# Both points measured with the harness of 78893902e, whose CPU wait is the submission's alone, as the Dec 16 baseline's is.
OUT=~/worktrees/scratch/tat-1076-comparison/old-harness; H=~/worktrees/streamlib/harness-before-every-wait
. ~/worktrees/t1091-work/bin/ci-gate.sh
mkdir -p $OUT
( cd $H && export CARGO_TARGET_DIR=$H/target CARGO_BUILD_JOBS=4; flock 9; run_cpu_job cargo build -p xtask ) 9> $GPU_LOCK > $OUT/xtask-build.log 2>&1
[ -x $H/target/debug/xtask ] && ! grep -q "^error" $OUT/xtask-build.log || { echo "STOPPED: the old harness did not build"; exit 1; }
echo "old harness built"
for point in milestone-2-merge:$HOME/worktrees/streamlib/m2-merge end-of-milestone-3:$HOME/worktrees/streamlib/tat-1082; do
  name=${point%%:*}; checkout=${point#*:}
  ( take_gpu_turn_and_lock || exit 75
    cd $H && echo "$name started $(date -u +%H:%M)" && timeout 10800 $H/target/debug/xtask stress-benchmark all --runs 3 --checkout $checkout --out $OUT/$name > $OUT/$name.log 2>&1
    echo "$name exit=$? $(date -u +%H:%M)" ) 9> $GPU_LOCK
done
echo COMPARE-DONE
