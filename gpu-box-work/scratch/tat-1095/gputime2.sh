#!/usr/bin/env bash
# gputime.sh: once part B's chain ends: (1) each commit's compiled graphs and pass times, (2) both stress scenes' stepped pictures, (3) one run per commit
S=~/worktrees/scratch/tat-1095; C=virtual-set-50-materials
while kill -0 3124354 2>/dev/null; do sleep 2; done
for r in 1 2; do
  [ $r = 1 ] ||   TREE=~/worktrees/tat-1095-a $S/build.sh gputime-pictures-a$r bash $S/stress-pictures.sh a$r
  TREE=~/worktrees/tat-1095 $S/build.sh gputime-pictures-b$r bash $S/stress-pictures.sh b$r
done
touch $S/gputime-pictures.done
W=~/worktrees/tat-1095-which
for c in ec5b80afd; do
  git -C $W checkout -q --detach $c || exit 1
  TREE=$W $S/build.sh gputime-unit-$c bash $S/unit-of-tree.sh unit-$c
  bash $S/bench.sh gputime-$c 1 $C-cubes-moving a=tat-1095-a=target/unit-final $c=tat-1095-which=target/unit-$c b=tat-1095=target/unit-plain
done
touch $S/gputime.done
