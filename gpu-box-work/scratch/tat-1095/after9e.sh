#!/usr/bin/env bash
# after9e.sh: once the GPU time runs end: the corrected storedeclared revert, the whole lavapipe suite once more on c9ff60ece, the two questions on part B, main and main before part A, the first look at part C, then the questions on it
S=~/worktrees/scratch/tat-1095; L=$HOME/worktrees/scratch/tat-1154/lvp
until [ -e $S/gputime.done ]; do sleep 5; done
( cd $S; ABORT=1 python3 revertsb2.py > revb2-c9ff60ece.txt 2>&1 ); touch $S/revb2.done
[ "$(git -C ~/worktrees/tat-1095 rev-parse --short=9 HEAD)" = c9ff60ece ] && [ -z "$(git -C ~/worktrees/tat-1095 status --short)" ] || { echo "part B's tree is not c9ff60ece, clean" > $S/after9.done; exit 1; }
TREE=~/worktrees/tat-1095 $S/build.sh b-c9ff60ece-lvp-rerun1 env VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast
touch $S/lvp-rerun1.done
bash $S/which.sh c9ff60ece 232c30aae 852be048f
touch $S/after9-which.done
$S/build.sh b-c9ff60ece-speed-debug bash $S/speedb.sh
$S/build.sh b-c9ff60ece-speed-release bash $S/speedb.sh --release
$S/build.sh b-c9ff60ece-timed-debug bash $S/timedb.sh
$S/build.sh b-c9ff60ece-timed-release bash $S/timedb.sh --release
touch $S/after9-speed.done
bash $S/lookc.sh 1
bash $S/which.sh tat-1095-c
touch $S/after9.done
