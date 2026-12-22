#!/bin/bash
WT=~/worktrees/streamlib/tat-1115
[ "$(git -C $WT rev-parse --short HEAD)" = "aa1768156" ] || exit 0
mkdir -p $WT/target/ev
exec flock ~/worktrees/t1091-work/gpu.lock bash ~/worktrees/t1091-work/bin/verify.sh $WT 3 yes
