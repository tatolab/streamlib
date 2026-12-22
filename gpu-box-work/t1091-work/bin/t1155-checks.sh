#!/bin/bash
# TAT-1155: xtask stress tests, the engine validation lane on lavapipe, the engine GPU subset, then the rig.
. ~/worktrees/t1091-work/bin/ci-gate.sh
A=~/worktrees/streamlib/tat-1155; OUT=~/worktrees/scratch/tat-1155; mkdir -p $OUT/rig
cd $A && export CARGO_BUILD_JOBS=4
L=~/worktrees/scratch/tat-1154/lvp
( flock 9; run_cpu_job cargo nextest run -p xtask -j4 -E 'test(/stress/)' ) 9> $GPU_LOCK > $OUT/xtask.log 2>&1; grep Summary $OUT/xtask.log
( flock 9; VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 \
  run_cpu_job cargo nextest run --profile ci-synchronization-validation -p streamlib-engine --lib --features streamlib-engine/hardware-tests -j4 ) 9> $GPU_LOCK > $OUT/lane.log 2>&1
grep -E "Summary|SIGABRT|  FAIL" $OUT/lane.log | sort -u | head
( take_gpu_turn_and_lock || exit 75
  nice -n 19 cargo nextest run -p streamlib-engine --lib -j4 --no-fail-fast -E 'test(/function_node_island|project_step_coordinator|step|stepped/)' > $OUT/engine-gpu.log 2>&1
  echo "engine gpu exit=$?" ) 9> $GPU_LOCK
grep Summary $OUT/engine-gpu.log
for attempt in 1 2 3; do
  ( flock 9; run_cpu_job cargo xtask build-runtime --release --machine-directories-under-a-test-root ) 9> $GPU_LOCK > $OUT/rig/build.log 2>&1
  grep -q "^Error" $OUT/rig/build.log || break; sleep 30
done
( flock 9; run_cpu_job cargo build -q -p xtask ) 9> $GPU_LOCK > $OUT/rig/xtask-build.log 2>&1
grep -qE "^(Error|error)" $OUT/rig/build.log && { echo "release unit failed"; exit 1; }
( take_gpu_turn_and_lock || exit 75
  echo "rig started $(date -u +%H:%M)"
  timeout 3600 $A/target/debug/xtask stress-benchmark virtual-set-50-materials-cubes-moving virtual-set-50-materials-camera-orbiting --runs 1 --unpaced --out $OUT/rig/after > $OUT/rig/after.log 2>&1
  echo "rig exit=$? $(date -u +%H:%M)" ) 9> $GPU_LOCK
echo T1155-DONE
