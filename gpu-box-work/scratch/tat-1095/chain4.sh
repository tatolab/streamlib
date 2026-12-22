#!/usr/bin/env bash
# the counted runs on the final speed commit
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095-a; H=$(git -C $TREE rev-parse --short HEAD)
L="VK_DRIVER_FILES=$HOME/worktrees/scratch/tat-1154/lvp/lvp_icd.x86_64.json LD_LIBRARY_PATH=$HOME/worktrees/scratch/tat-1154/lvp"
V="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
N="cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast"
BASE=686e40863 $S/build.sh a-$H-gate bash $S/gate.sh
$S/build.sh a-$H-lvp env $L $V $N
$S/build.sh a-$H-hw env $V $N --features streamlib-engine/hardware-tests
$S/build.sh a-$H-pictures bash $S/pictures.sh
touch $S/chain4-$H.done
