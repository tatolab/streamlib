#!/bin/bash
# TAT-1157 on the rig: host waits on the GPU per node and op on the virtual set with segmentation and depth, this branch and its base.
OUT=~/worktrees/scratch/tat-1157/rig; A=~/worktrees/streamlib/tat-1157; B=~/worktrees/streamlib/tat-1156
P=virtual-set-with-segmentation-and-depth
mkdir -p $OUT
. ~/worktrees/t1091-work/bin/ci-gate.sh
cpu() { ( flock 9; run_cpu_job "$@" ) 9> $GPU_LOCK; }
( cd $A && CARGO_BUILD_JOBS=4 cpu cargo build -q -p xtask > $OUT/xtask-build.log 2>&1; echo "xtask build exit=$?" )
for w in $A $B; do
  ( cd $w && CARGO_BUILD_JOBS=4 cpu cargo xtask build-runtime --release --machine-directories-under-a-test-root > $OUT/unit-$(basename $w).log 2>&1 )
  grep -qE "^(Error|error)" $OUT/unit-$(basename $w).log && { echo "unit build failed in $w"; exit 1; }
  echo "unit built in $w: $(command ls -l --time-style=+%H:%M $w/target/tatolab-runtime/bin/tatolabd | awk '{print $6}')"
done
rm -rf $OUT/after $OUT/before
for point in after:$A before:$B; do
  name=${point%%:*}; checkout=${point#*:}
  ( take_gpu_turn_and_lock || exit 75
    cd $A && export RUST_LOG=info,streamlib_engine::core::compiler::compiler_ops::subprocess_bridge::host_wait_on_the_gpu_logged=debug && echo "$name started $(date -u +%H:%M)" && timeout 5400 $A/target/debug/xtask stress-benchmark $P --runs 2 --first-frames-within-seconds 300 --checkout $checkout --out $OUT/$name > $OUT/$name.log 2>&1
    echo "$name exit=$? $(date -u +%H:%M)" ) 9> $GPU_LOCK
done
for name in after before; do f=$(find $OUT/$name -name tatolabd.log | head -1); echo "$name: $(grep -c "host wait on the GPU" $f) waits in $f"; done
echo RIG-DONE
L=~/worktrees/scratch/tat-1154/lvp
( take_gpu_turn_and_lock || exit 75
  cd $A && VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 CARGO_BUILD_JOBS=4 nice -n 19 cargo nextest run --profile ci-synchronization-validation -p streamlib-engine --lib --features streamlib-engine/hardware-tests -j4 > $OUT/lane.log 2>&1; echo "lane exit=$?"
  STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 CARGO_BUILD_JOBS=4 nice -n 19 cargo nextest run -p streamlib-engine --lib --features streamlib-engine/hardware-tests -j4 --no-fail-fast -E 'test(/subprocess_escalate|pass_lists|surface_share|export_staging|tensor|storage_buffer/)' > $OUT/rtx-syncval.log 2>&1; echo "rtx syncval exit=$?" ) 9> $GPU_LOCK
grep -E "Summary" $OUT/lane.log $OUT/rtx-syncval.log
echo CHECKS-DONE
