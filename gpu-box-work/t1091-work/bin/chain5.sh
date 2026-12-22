#!/bin/bash
until grep -q "VERIFY DONE" ~/worktrees/streamlib/t1091s6cfix2/target/ev/sweeps/summary.txt 2>/dev/null; do sleep 60; done
sleep 1200
WT=~/worktrees/streamlib/t1091s6afix2; [ "$(git -C $WT rev-parse --short HEAD)" = "c764800ac" ] && { rm -rf $WT/target/ev/sweeps; bash ~/worktrees/t1091-work/bin/verify.sh $WT 3 no > $WT/target/ev/verify-run.log 2>&1; }
