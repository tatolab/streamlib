#!/usr/bin/env bash
S=~/worktrees/scratch/tat-1095
until grep -q "^== rc=" ~/worktrees/logs/tat-1095-fastunit1.log 2>/dev/null; do sleep 3; done
grep -q "^== rc=0" ~/worktrees/logs/tat-1095-fastunit1.log || exit 1
exec $S/bench.sh fast1 3 two-scene-renders,virtual-set-50-materials-cubes-moving main=tat-1095-main=target/unit-plain a=tat-1095-a=target/unit-plain fast=tat-1095-a=target/unit-fast
