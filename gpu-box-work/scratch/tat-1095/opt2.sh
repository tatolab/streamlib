cd ~/worktrees/scratch/tat-1095; while ! grep -q "^#.*Summary" rev-host.txt 2>/dev/null || [ "$(grep -c '^#' rev-host.txt)" != 2 ]; do sleep 5; done; sleep 10
for d in ~/worktrees/tat-1095 ~/worktrees/tat-1095-main; do [ "$(git -C $d status --short | wc -l)" = 0 ] || { echo dirty; exit 1; }; done
N=5 ./w.sh speedopt-f4b bash $PWD/speedopt.sh; while ! grep -q "^== rc\|^no turn" ~/worktrees/logs/tat-1095-speedopt-f4b.log; do sleep 5; done; echo opt2-done
