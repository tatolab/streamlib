#!/bin/bash
until grep -q "RERUN DONE" ~/worktrees/streamlib/t1091s6cfix/target/ev/stepped-rerun.log 2>/dev/null; do sleep 60; done
WT=~/worktrees/streamlib/t1091s6cfix2; [ "$(git -C $WT rev-parse --short HEAD)" = "1a21ff88a" ] && bash ~/worktrees/t1091-work/bin/verify.sh $WT 1 yes > $WT/target/ev/verify-run.log 2>&1
