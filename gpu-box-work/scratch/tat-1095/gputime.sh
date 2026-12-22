#!/usr/bin/env bash
# gputime.sh: once part B's chain ends: (1) each commit's compiled graphs and pass times, (2) both stress scenes' stepped pictures, (3) one run per commit
S=~/worktrees/scratch/tat-1095; C=virtual-set-50-materials
until [ -e $S/chain9.done ]; do sleep 5; done
for t in tat-1095-a tat-1095; do [ -z "$(git -C ~/worktrees/$t status --short)" ] || { echo "$t is not clean" > $S/gputime.done; exit 1; }; done
TREE=~/worktrees/tat-1095-a $S/build.sh gputime-unit-a bash $S/unit-of-tree.sh unit-graphs $S/graphs.py
TREE=~/worktrees/tat-1095 $S/build.sh gputime-unit-b bash $S/unit-of-tree.sh unit-graphs $S/graphs.py
bash $S/bench.sh gputime-graphs 1 $C-cubes-moving,$C-camera-orbiting a=tat-1095-a=target/unit-graphs b=tat-1095=target/unit-graphs
touch $S/gputime-graphs.done
for r in 1 2; do
  TREE=~/worktrees/tat-1095-a $S/build.sh gputime-pictures-a$r bash $S/stress-pictures.sh a$r
  TREE=~/worktrees/tat-1095 $S/build.sh gputime-pictures-b$r bash $S/stress-pictures.sh b$r
done
touch $S/gputime-pictures.done
W=~/worktrees/tat-1095-which
for c in ec5b80afd 532712236; do
  git -C $W checkout -q --detach $c || exit 1
  TREE=$W $S/build.sh gputime-unit-$c bash $S/unit-of-tree.sh unit-$c
  bash $S/bench.sh gputime-$c 1 $C-cubes-moving a=tat-1095-a=target/unit-final $c=tat-1095-which=target/unit-$c b=tat-1095=target/unit-plain
done
touch $S/gputime.done
