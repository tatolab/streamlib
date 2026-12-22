#!/usr/bin/env bash
# after9f.sh: once TAT-1166's job is done, what part B's handover still needs: the corrected storedeclared revert, the whole lavapipe suite once more on c9ff60ece, the two questions on part B, main and main before part A, then ec5b80afd's build and its run next to parts A and B
S=~/worktrees/scratch/tat-1095; L=$HOME/worktrees/scratch/tat-1154/lvp; W=~/worktrees/tat-1095-which; c=ec5b80afd
until [ -e ~/worktrees/scratch/tat-1166/all.done ]; do sleep 5; done
( cd $S; ABORT=1 python3 revertsb2.py > revb2-c9ff60ece.txt 2>&1 ); touch $S/revb2.done
[ "$(git -C ~/worktrees/tat-1095 rev-parse --short=9 HEAD)" = c9ff60ece ] && [ -z "$(git -C ~/worktrees/tat-1095 status --short)" ] || { echo "part B's tree is not c9ff60ece, clean" > $S/after9.done; exit 1; }
TREE=~/worktrees/tat-1095 $S/build.sh b-c9ff60ece-lvp-rerun1 env VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast
touch $S/lvp-rerun1.done
bash $S/which.sh c9ff60ece 232c30aae 852be048f
touch $S/after9-which.done
git -C $W checkout -q --detach $c || { echo "no checkout of $c" > $S/gputime.done; exit 1; }
TREE=$W $S/build.sh gputime-unit-$c bash $S/unit-of-tree.sh unit-$c
bash $S/bench.sh gputime-$c 1 virtual-set-50-materials-cubes-moving a=tat-1095-a=target/unit-final $c=tat-1095-which=target/unit-$c b=tat-1095=target/unit-plain
touch $S/gputime.done
