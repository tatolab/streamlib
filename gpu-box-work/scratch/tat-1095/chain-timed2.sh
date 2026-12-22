#!/usr/bin/env bash
S=~/worktrees/scratch/tat-1095
until grep -q "^== rc=" ~/worktrees/logs/tat-1095-timedunits1.log 2>/dev/null; do sleep 3; done
grep -q "^== rc=0" ~/worktrees/logs/tat-1095-timedunits1.log || exit 1
rm -f $S/ticks/*
exec $S/bench.sh timed1 1 two-scene-renders,virtual-set-50-materials-cubes-moving main=tat-1095-main=target/unit-timed a=tat-1095-a=target/unit-timed
