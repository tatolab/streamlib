#!/usr/bin/env bash
# timedb.sh [cargo flags]: speedb.sh with the timers in all three trees, restored after
s=~/worktrees/scratch/tat-1095; W=~/worktrees; O="$W/tat-1095 $W/tat-1095-a $W/tat-1095-main"
for d in $O; do cd $d; [ "$(git status --short | wc -l)" = 0 ] || { echo dirty $d; exit 1; }; done
restore(){ for d in $O; do git -C $d checkout -q -- runtime; echo "restored $d changed $(git -C $d status --short | wc -l)"; done; }
trap restore EXIT
for d in $O; do python3 $s/timers.py $d || exit 1; done
N=3 bash $s/speedb.sh "$@"
