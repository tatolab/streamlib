#!/bin/bash
# TAT-1154 on the rig: the moving cubes, the still set and the orbiting camera on this branch.
OUT=~/worktrees/scratch/tat-1154/rig; A=~/worktrees/streamlib/tat-1154
STILL=$A/tests/project-on-runtime/stress-projects/virtual-set-50-materials-still.comp.json
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
( cd $A && export CARGO_BUILD_JOBS=4
  for attempt in 1 2 3; do
    cpu cargo xtask build-runtime --release --machine-directories-under-a-test-root > $OUT/build.log 2>&1
    grep -q "^Error" $OUT/build.log || break
    echo "release unit attempt $attempt failed: $(grep -m1 '^Error' $OUT/build.log)"; sleep 30
  done
  cpu cargo build -q -p xtask > $OUT/xtask-build.log 2>&1; echo "xtask build exit=$?" )
grep -qE "^(Error|error)" $OUT/build.log && { echo "release unit failed; stopping"; exit 1; }
echo "release unit built"
cp $OUT/virtual-set-50-materials-still.comp.json $STILL
P="virtual-set-50-materials-cubes-moving virtual-set-50-materials-still virtual-set-50-materials-camera-orbiting"
( take_gpu_turn_and_lock || exit 75
  cd $A && echo "after started $(date -u +%H:%M)" && timeout 7200 $A/target/debug/xtask stress-benchmark $P --runs 3 --unpaced --out $OUT/after > $OUT/after.log 2>&1
  echo "after exit=$? $(date -u +%H:%M)" ) 9> $GPU_LOCK
rm -f $STILL
echo RIG-DONE
