cd ~/worktrees/scratch/tat-1095; while ! grep -q "^== rc\|^no turn" ~/worktrees/logs/tat-1095-timed-opt1.log 2>/dev/null; do sleep 5; done; sleep 5
[ "$(git -C ~/worktrees/tat-1095 status --short | wc -l)" = 0 ] || { echo dirty; exit 1; }
ABORT=1 python3 reverts.py hostfull hostnarrow > rev-host.txt 2>&1; echo host-done
