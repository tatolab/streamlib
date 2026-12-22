#!/bin/bash
OUT=~/worktrees/scratch/tat-1076-comparison; H=~/worktrees/streamlib/tat-1082; M2=~/worktrees/streamlib/m2-merge
. ~/worktrees/t1091-work/bin/ci-gate.sh
for try in 1 2 3; do
  ( cd $M2 && export CARGO_TARGET_DIR=$M2/target CARGO_BUILD_JOBS=4; flock 9; run_cpu_job cargo xtask build-runtime --release --machine-directories-under-a-test-root ) 9> $GPU_LOCK > $OUT/build-m2-merge-$try.log 2>&1
  if [ -x $M2/target/tatolab-runtime/bin/tatolabd ] && ! grep -q "^Error" $OUT/build-m2-merge-$try.log; then echo "m2 release unit built on try $try"; break; fi
  echo "m2 build try $try failed: $(grep -m1 '^Error' $OUT/build-m2-merge-$try.log | cut -c1-160)"; sleep 60
done
[ -x $M2/target/tatolab-runtime/bin/tatolabd ] || { echo "STOPPED: no milestone-2 unit"; exit 1; }
( take_gpu_turn_and_lock || exit 75
  cd $H && echo "milestone-2-merge started $(date -u +%H:%M)" && timeout 10800 $H/target/debug/xtask stress-benchmark all --runs 3 --checkout $M2 --out $OUT/milestone-2-merge > $OUT/milestone-2-merge.log 2>&1
  echo "milestone-2-merge exit=$? $(date -u +%H:%M)" ) 9> $GPU_LOCK
echo COMPARE-DONE
