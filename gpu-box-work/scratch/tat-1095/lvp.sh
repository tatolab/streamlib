#!/usr/bin/env bash
# lvp.sh <name> <nextest args...>: lavapipe with synchronization validation
n=$1; shift
~/worktrees/scratch/tat-1095/w.sh $n env VK_DRIVER_FILES=$HOME/worktrees/scratch/tat-1154/lvp/lvp_icd.x86_64.json LD_LIBRARY_PATH=$HOME/worktrees/scratch/tat-1154/lvp STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast "$@"
grep -E "Summary|^error|  FAIL|SIGABRT|TIMEOUT|FLAKY" ~/worktrees/logs/tat-1095-$n.log | sort -u | head -60
