#!/bin/bash
WT=~/worktrees/streamlib/tat-1083
[ "$(git -C $WT rev-parse --short HEAD)" = "03bbe7e84" ] || exit 0
exec flock ~/worktrees/t1091-work/gpu.lock bash -c 'rm -rf '$WT'/target/ev/sweeps; mkdir -p '$WT'/target/ev; bash ~/worktrees/t1091-work/bin/verify.sh '$WT' 1 yes > '$WT'/target/ev/verify-run.log 2>&1'
