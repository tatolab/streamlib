#!/bin/bash
# PR 4366: the write-back test under lavapipe with sync validation and abort-on-error, as CI's lane runs it.
. ~/worktrees/t1091-work/bin/ci-gate.sh
cd ~/worktrees/streamlib/tat-1154-vfix && export CARGO_BUILD_JOBS=4
( flock 9; run_cpu_job cargo nextest run -p streamlib-engine --lib --features streamlib-engine/hardware-tests --no-run ) 9> $GPU_LOCK > ~/worktrees/logs/t1154-vfix-build.log 2>&1
grep -E "^error" ~/worktrees/logs/t1154-vfix-build.log | head -5
L=~/worktrees/scratch/tat-1154/lvp
( flock 9
  VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 \
  nice -n 19 cargo nextest run -p streamlib-engine --lib --features streamlib-engine/hardware-tests -j4 --no-fail-fast ${FILTER:--E 'test(/a_pixel_buffer_written_once_the_gpu_read_it_tests/)'} > ~/worktrees/logs/t1154-vfix-tests.log 2>&1
  echo "tests exit=$?" ) 9> $GPU_LOCK
grep -E "Summary|FAIL|VUID" ~/worktrees/logs/t1154-vfix-tests.log | head -20
echo VFIX-DONE
