#!/usr/bin/env bash
# pictures-b1.sh: part B's first stepped picture run once more, without anti-aliasing, once part A's is done
S=~/worktrees/scratch/tat-1095
until [ -e $S/gputime-pictures-a1.done ]; do sleep 2; done
mv ~/worktrees/logs/tat-1095-gputime-pictures-b1.log ~/worktrees/logs/tat-1095-gputime-pictures-b1-anti-aliased.log
TREE=~/worktrees/tat-1095 $S/build.sh gputime-pictures-b1 bash $S/stress-pictures.sh b1; touch $S/gputime-pictures-b1.done
