#!/usr/bin/env bash
# beat2.sh: once final2.sh is done, the beat comparison on both trees
cd ~/worktrees/scratch/tat-1095; while ! tail -1 final-f4.txt | grep -q "done$"; do sleep 5; done
w(){ ./w.sh "$@" >/dev/null; while ! grep -q "^== rc\|^no turn" ~/worktrees/logs/tat-1095-$1.log; do sleep 5; done; }
N=20 w beat-branch-f4b bash $PWD/beat.sh
N=20 TREE=~/worktrees/tat-1095-main w beat-main-f4b bash $PWD/beat.sh
echo done
