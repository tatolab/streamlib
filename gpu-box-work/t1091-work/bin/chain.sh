#!/bin/bash
until grep -q "VERIFY DONE" ~/worktrees/streamlib/t1091s6c/target/ev/sweeps/summary.txt 2>/dev/null; do sleep 60; done
WT=~/worktrees/streamlib/t1091s6bfix; [ "$(git -C $WT rev-parse --short HEAD)" = "08b50e82d" ] && bash ~/worktrees/t1091-work/bin/verify.sh $WT 1 no > $WT/target/ev/verify-run.log 2>&1
WT=~/worktrees/streamlib/t1091s6afix2; [ "$(git -C $WT rev-parse --short HEAD)" = "223fc4fb1" ] && bash ~/worktrees/t1091-work/bin/verify.sh $WT 3 no > $WT/target/ev/verify-run.log 2>&1
