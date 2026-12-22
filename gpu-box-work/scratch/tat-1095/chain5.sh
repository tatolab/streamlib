#!/usr/bin/env bash
# everything that counts, on the final speed commit
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095-a; cd $TREE; H=$(git rev-parse --short HEAD)
[ -z "$(git status --short)" ] || exit 1
L="VK_DRIVER_FILES=$HOME/worktrees/scratch/tat-1154/lvp/lvp_icd.x86_64.json LD_LIBRARY_PATH=$HOME/worktrees/scratch/tat-1154/lvp"
V="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
N="cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast"
BASE=686e40863 $S/build.sh a-$H-gate bash $S/gate.sh
T=runtime/streamlib-engine/src/core/context/gpu_context/render_graph_compile/tests
python3 $S/oldnew.py $TREE && $S/build.sh a-$H-oldnew $N --success-output final -E 'test(tmp_old_and_new)'
git checkout -q -- runtime; rm -f $T/old_compile.rs $T/old_planning.rs
$S/build.sh a-$H-reverts python3 $S/revertsa.py
[ -z "$(git status --short)" ] || { echo dirty > $S/chain5-$H.done; exit 1; }
$S/build.sh a-$H-lvp env $L $V $N
$S/build.sh a-$H-hw env $V $N --features streamlib-engine/hardware-tests
$S/build.sh a-$H-unit bash $S/unit-of-tree.sh unit-final
C=virtual-set-50-materials
bash $S/bench.sh final1 3 two-scene-renders,$C-cubes-moving,$C-camera-orbiting main=tat-1095-main=target/unit-plain fix=tat-1095-a=target/unit-final
$S/build.sh a-$H-pictures bash $S/pictures.sh
touch $S/chain5-$H.done
