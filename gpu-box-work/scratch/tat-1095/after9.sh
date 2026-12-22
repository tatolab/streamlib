#!/usr/bin/env bash
# after9.sh: once part B's chain ends, the two questions on part B, main and main before part A, then the first look at part C, then the questions on it
S=~/worktrees/scratch/tat-1095
until [ -e $S/chain9.done ]; do sleep 5; done
bash $S/which.sh c9ff60ece 232c30aae 852be048f
bash $S/lookc.sh 1
bash $S/which.sh tat-1095-c
touch $S/after9.done
