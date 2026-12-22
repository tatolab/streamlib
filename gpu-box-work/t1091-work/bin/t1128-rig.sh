#!/bin/bash
# TAT-1128 on the rig: the moving cubes, the still set and the orbiting camera, before (4e1871bda, as main) and after.
OUT=~/worktrees/scratch/tat-1128/rig; A=~/worktrees/streamlib/tat-1128; B=~/worktrees/streamlib/tat-1082
STILL=$A/tests/project-on-runtime/stress-projects/virtual-set-50-materials-still.comp.json
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
( cd $A && export CARGO_BUILD_JOBS=4
  cpu bash scripts/stage_slang_compiler_libraries.sh > $OUT/slang.log 2>&1; echo "slang exit=$?"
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
for point in after:$A before:$B; do
  name=${point%%:*}; checkout=${point#*:}
  ( take_gpu_turn_and_lock || exit 75
    cd $A && echo "$name started $(date -u +%H:%M)" && timeout 7200 $A/target/debug/xtask stress-benchmark $P --runs 3 --unpaced --checkout $checkout --out $OUT/$name > $OUT/$name.log 2>&1
    echo "$name exit=$? $(date -u +%H:%M)" ) 9> $GPU_LOCK
done
rm -f $STILL
echo RIG-DONE
