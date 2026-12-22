#!/bin/bash
# TAT-1156: the escalate graphics tests on the RTX 3090 under sync validation with abort-on-error (lavapipe exports no semaphore, so the tensor-timeline path only runs here).
. ~/worktrees/t1091-work/bin/ci-gate.sh
cd ~/worktrees/streamlib/tat-1156; OUT=~/worktrees/scratch/tat-1156; mkdir -p $OUT
( take_gpu_turn_and_lock || exit 75
  STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 CARGO_BUILD_JOBS=4 nice -n 19 cargo nextest run -p streamlib-engine --lib --features streamlib-engine/hardware-tests -j4 --no-fail-fast -E 'test(/subprocess_escalate|pass_lists|surface_share|tensor|storage_buffer/)' > $OUT/rtx-syncval.log 2>&1
  echo "syncval exit=$?" ) 9> $GPU_LOCK
grep -E "Summary|SIGABRT|  FAIL" $OUT/rtx-syncval.log | sort -u | head -20
echo SYNCVAL-DONE
