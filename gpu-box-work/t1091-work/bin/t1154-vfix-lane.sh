#!/bin/bash
# PR 4366: the engine lib tests under the bundled lavapipe with sync validation and abort-on-error, as CI's lane.
cd ~/worktrees/streamlib/tat-1154-vfix
L=~/worktrees/scratch/tat-1154/lvp
VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 CARGO_BUILD_JOBS=4 \
  nice -n 19 cargo nextest run --profile ci-synchronization-validation -p streamlib-engine --lib --features streamlib-engine/hardware-tests -j4 > ~/worktrees/logs/t1154-vfix-lane.log 2>&1
echo "lane exit=$?"
grep -E "Summary|SIGABRT|  FAIL" ~/worktrees/logs/t1154-vfix-lane.log | sort -u | head -20
echo LANE-DONE
