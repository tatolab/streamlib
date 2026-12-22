#!/usr/bin/env bash
# pictures-a1.sh: part A's first stepped picture run once more, its first try having failed in the test's own code
S=~/worktrees/scratch/tat-1095
until [ -e $S/gputime-pictures.done ]; do sleep 2; done
TREE=~/worktrees/tat-1095-a $S/build.sh gputime-pictures-a1 bash $S/stress-pictures.sh a1; touch $S/gputime-pictures-a1.done
