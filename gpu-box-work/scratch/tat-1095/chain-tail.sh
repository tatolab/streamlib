#!/usr/bin/env bash
S=~/worktrees/scratch/tat-1095
until grep -q "^== done" ~/worktrees/logs/tat-1095-bench-fix2.log; do sleep 3; done
exec bash $S/bench.sh tail8 8 virtual-set-50-materials-cubes-moving main=tat-1095-main=target/unit-plain fix=tat-1095-a=target/unit-fix
