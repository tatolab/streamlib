#!/usr/bin/env bash
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095-a; C=virtual-set-50-materials
until grep -q "^== done" ~/worktrees/logs/tat-1095-bench-tail8.log 2>/dev/null; do sleep 3; done
$S/build.sh fixunit2 bash $S/unit-of-tree.sh unit-fix-timed $S/stimers-fix.py
mv $S/ticks $S/ticks-timed1; mkdir $S/ticks
bash $S/bench.sh timed2 1 two-scene-renders,$C-cubes-moving,$C-camera-orbiting main=tat-1095-main=target/unit-timed fix=tat-1095-a=target/unit-fix-timed
F=packages/tatolab-scene/python/tatolab/scene/scene_render_timings.py
python3 $S/gcpatch.py $TREE && bash $S/bench.sh gc1 1 $C-cubes-moving fix=tat-1095-a=target/unit-fix
git -C $TREE checkout -- $F
touch $S/chain2.measured
$S/build.sh a-reverts python3 $S/revertsa.py
BASE=686e40863 $S/build.sh a-gate1 bash $S/gate.sh
touch $S/chain2.done
