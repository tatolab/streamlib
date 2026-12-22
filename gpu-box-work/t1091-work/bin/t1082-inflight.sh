#!/bin/bash
# The tests with a tick still on the GPU, CPU only (bundled lavapipe).
WT=~/worktrees/streamlib/tat-1082-edit; OUT=~/worktrees/scratch/tat-1082; cd $WT || exit 1
export CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=4
. ~/worktrees/t1091-work/bin/ci-gate.sh
D=$WT/target/bundled_vulkan_driver
( flock 9; run_cpu_job env VK_DRIVER_FILES=$D/lvp_icd.x86_64.json LD_LIBRARY_PATH=$D cargo nextest run --no-fail-fast --locked -p streamlib-engine --lib --features hardware-tests -E 'test(in_flight)' ) 9> $GPU_LOCK > $OUT/inflight.log 2>&1
echo "inflight exit=$? $(grep -a Summary $OUT/inflight.log | sed 's/^ *//')"; echo "INFLIGHT DONE"
