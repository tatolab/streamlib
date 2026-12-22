#!/usr/bin/env bash
S=~/worktrees/scratch/tat-1095
until grep -q "^== done" ~/worktrees/logs/tat-1095-bench-timed1.log 2>/dev/null; do sleep 3; done
TREE=~/worktrees/tat-1095-a $S/build.sh fastunit1 bash $S/timed-units.sh unit-fast $S/fast.py tat-1095-a
grep -q "^== rc=0" ~/worktrees/logs/tat-1095-fastunit1.log
