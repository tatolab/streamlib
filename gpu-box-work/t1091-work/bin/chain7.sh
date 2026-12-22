#!/bin/bash
WT=~/worktrees/streamlib/tat-1083
[ "$(git -C $WT rev-parse --short HEAD)" = "1c61c2ad5" ] || exit 0
exec flock ~/worktrees/t1091-work/gpu.lock bash -c 'rm -rf '$WT'/target/ev/sweeps; bash ~/worktrees/t1091-work/bin/verify.sh '$WT' 3 yes > '$WT'/target/ev/verify-run.log 2>&1'
