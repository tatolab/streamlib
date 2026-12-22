#!/usr/bin/env bash
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095-a
$S/build.sh fixunit1 bash $S/unit-of-tree.sh unit-fix
grep -q "^== rc=0" ~/worktrees/logs/tat-1095-fixunit1.log || exit 1
exec $S/bench.sh fix1 1 two-scene-renders,virtual-set-50-materials-cubes-moving,virtual-set-50-materials-camera-orbiting main=tat-1095-main=target/unit-plain a=tat-1095-a=target/unit-plain fix=tat-1095-a=target/unit-fix
