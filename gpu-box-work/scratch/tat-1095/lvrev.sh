#!/usr/bin/env bash
# lvrev.sh <name> <file> <old> <new> <filter>: revert.sh on lavapipe under sync validation
export VK_DRIVER_FILES=$HOME/worktrees/scratch/tat-1154/lvp/lvp_icd.x86_64.json LD_LIBRARY_PATH=$HOME/worktrees/scratch/tat-1154/lvp STREAMLIB_VULKAN_SYNC_VALIDATION=1
~/worktrees/scratch/tat-1095/revert.sh "$@"
grep -E "^ +(FAIL|SIGABRT|TIMEOUT) |Summary|panicked|^    [a-z].*" ~/worktrees/logs/tat-1095-revert-$1.log | cut -c1-260 | sort -u | head -${MAX:-14}
