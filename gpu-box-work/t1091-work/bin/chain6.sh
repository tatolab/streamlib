#!/bin/bash
# Verify 6a follow-up 2 once the TAT-1084 GPU work is released (go file) and the GPU is free.
until [ -f ~/worktrees/t1091-work/.go-6afix2 ]; do sleep 60; done
while pgrep -x cargo-nextest >/dev/null || pgrep -x xtask >/dev/null || pgrep -x tatolabd >/dev/null || pgrep -x Runner.Worker >/dev/null; do sleep 60; done
WT=~/worktrees/streamlib/t1091s6afix2
[ "$(git -C $WT rev-parse --short HEAD)" = "8ba4f396e" ] && { rm -rf $WT/target/ev/sweeps; mkdir -p $WT/target/ev; bash ~/worktrees/t1091-work/bin/verify.sh $WT 3 no > $WT/target/ev/verify-run.log 2>&1; }
