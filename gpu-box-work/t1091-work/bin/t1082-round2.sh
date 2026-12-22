#!/bin/bash
# In-flight tests (CPU), then the release build with the counters, then the paced 1080p and 4K measurement (GPU).
B=~/worktrees/t1091-work/bin
bash $B/t1082-inflight.sh
: > ~/worktrees/logs/tat-1082-build.log
bash $B/t1082-build.sh > ~/worktrees/logs/tat-1082-build.log 2>&1
cat ~/worktrees/logs/tat-1082-build.log
grep -q "release build exit=0" ~/worktrees/logs/tat-1082-build.log || { echo "STOPPED: build failed"; exit 1; }
cd ~/worktrees/streamlib/tat-1082 && CARGO_TARGET_DIR=$PWD/target CARGO_BUILD_JOBS=4 nice -n 19 cargo build -p xtask > ~/worktrees/scratch/tat-1082/xtask-build.log 2>&1; echo "xtask build exit=$?"
echo "waiting for the rig $(date +%T)"
bash $B/t1082-check.sh
echo "ROUND2 DONE"
