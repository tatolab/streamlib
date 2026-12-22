#!/usr/bin/env bash
# after9g.sh: the 3090 half of the two questions while tat-1166's experiment pauses, then, once that is all done, ec5b80afd's build and run
S=~/worktrees/scratch/tat-1095; X=~/worktrees/scratch/tat-1166; W=~/worktrees/tat-1095-which; c=ec5b80afd
b_is_clean() { [ "$(git -C ~/worktrees/tat-1095 rev-parse --short=9 HEAD)" = c9ff60ece ] && [ -z "$(git -C ~/worktrees/tat-1095 status --short)" ]; }
until [ -e $X/pause-1 ]; do sleep 5; done
(
  trap 'touch '"$X"'/resume-1 '"$S"'/after9-which.done' EXIT
  bash $S/which-hw.sh c9ff60ece 232c30aae
)
until [ -e $X/all.done ]; do sleep 5; done
b_is_clean || { echo "part B's tree is not c9ff60ece, clean" > $S/gputime.done; exit 1; }
git -C $W checkout -q --detach $c || { echo "no checkout of $c" > $S/gputime.done; exit 1; }
TREE=$W $S/build.sh gputime-unit-$c bash $S/unit-of-tree.sh unit-$c
bash $S/bench.sh gputime-$c 1 virtual-set-50-materials-cubes-moving a=tat-1095-a=target/unit-final $c=tat-1095-which=target/unit-$c b=tat-1095=target/unit-plain
touch $S/gputime.done
