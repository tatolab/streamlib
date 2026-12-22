#!/bin/bash
WT=~/worktrees/streamlib/tat-1115
[ "$(git -C $WT rev-parse --short HEAD)" = "115476055" ] || exit 0
mkdir -p $WT/target/ev
exec flock ~/worktrees/t1091-work/gpu.lock bash -c 'bash ~/worktrees/t1091-work/bin/verify.sh '$WT' 3 yes > '$WT'/target/ev/verify-run.log 2>&1'
