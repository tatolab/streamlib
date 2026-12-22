#!/bin/bash
until grep -q "VERIFY DONE" ~/worktrees/streamlib/t1091s6afix2/target/ev/sweeps/summary.txt 2>/dev/null; do sleep 60; done
WT=~/worktrees/streamlib/t1091s6cfix; [ "$(git -C $WT rev-parse --short HEAD)" = "063654d1c" ] && bash ~/worktrees/t1091-work/bin/verify.sh $WT 1 yes > $WT/target/ev/verify-run.log 2>&1
