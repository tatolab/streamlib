#!/usr/bin/env bash
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095-a
until [ -e $S/chain2.done ]; do sleep 2; done
cd $TREE; [ -z "$(git status --short)" ] || { echo dirty > $S/chain3.done; exit 1; }
python3 $S/statetests.py && cargo fmt
L="VK_DRIVER_FILES=$HOME/worktrees/scratch/tat-1154/lvp/lvp_icd.x86_64.json LD_LIBRARY_PATH=$HOME/worktrees/scratch/tat-1154/lvp"
$S/build.sh a-state1 env $L STREAMLIB_VULKAN_SYNC_VALIDATION=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast -E 'test(render_graph) + test(pass_lowering) + test(pass_list) + test(pass_recording)'
grep -q "^== rc=0" ~/worktrees/logs/tat-1095-a-state1.log && $S/build.sh a-reverts-entry python3 $S/revertsa.py entrycheck entrylayoutonly entrywriter entrywritten entryvisible entryreads
touch $S/chain3.done
