#!/usr/bin/env bash
S=~/worktrees/scratch/tat-1095
until grep -q "^== done" ~/worktrees/logs/tat-1095-bench-plain2.log; do sleep 5; done
TREE=~/worktrees/tat-1095-main $S/build.sh timedunits1 bash $S/timed-units.sh unit-timed $S/stimers.py tat-1095-main tat-1095-a
