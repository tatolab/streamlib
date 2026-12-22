#!/usr/bin/env bash
# gputime3.sh: once part B's second picture run ends, let the other two picture runs go; once TAT-1166's job is done, ec5b80afd's build and its run next to parts A and B
S=~/worktrees/scratch/tat-1095; C=virtual-set-50-materials; W=~/worktrees/tat-1095-which; c=ec5b80afd
while kill -0 3215472 2>/dev/null; do sleep 2; done
touch $S/gputime-pictures.done
until [ -e ~/worktrees/scratch/tat-1166/all.done ]; do sleep 5; done
git -C $W checkout -q --detach $c || { echo "no checkout of $c" > $S/gputime.done; exit 1; }
TREE=$W $S/build.sh gputime-unit-$c bash $S/unit-of-tree.sh unit-$c
bash $S/bench.sh gputime-$c 1 $C-cubes-moving a=tat-1095-a=target/unit-final $c=tat-1095-which=target/unit-$c b=tat-1095=target/unit-plain
touch $S/gputime.done
