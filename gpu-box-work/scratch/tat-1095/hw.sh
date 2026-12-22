#!/usr/bin/env bash
# hw.sh <name> <nextest args...>: the 3090 with synchronization validation
n=$1; shift
~/worktrees/scratch/tat-1095/w.sh $n env STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --features streamlib-engine/hardware-tests --lib "$@"
grep -E "Summary|^error|  FAIL|SIGABRT|TIMEOUT|FLAKY" ~/worktrees/logs/tat-1095-$n.log | sort -u | head -60
