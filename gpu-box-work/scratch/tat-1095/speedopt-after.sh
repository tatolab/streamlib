cd ~/worktrees/scratch/tat-1095; while ! grep -q "^done" beat2.txt; do sleep 5; done
N=6 ./w.sh speedopt-f4 bash $PWD/speedopt.sh; while ! grep -q "^== rc\|^no turn" ~/worktrees/logs/tat-1095-speedopt-f4.log; do sleep 5; done; echo done
