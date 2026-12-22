#!/usr/bin/env bash
# hashes.sh WORKTREE NAME SDK_DIST : the stepped-clock picture test, after waiting for a free GPU.
set -u
until ! pgrep -x cargo-nextest >/dev/null && ! pgrep -x stress-benchmar >/dev/null && ! pgrep -x xtask >/dev/null; do sleep 5; done
cd ~/worktrees/streamlib/$1/tests/project-on-runtime && unset TMPDIR
echo "start $(date +%T)"
UV_FIND_LINKS=$3 .venv/bin/pytest -v test_scene_render_stepped_pictures.py -p no:cacheprovider -W error::UserWarning > ~/worktrees/t1091-work/tat-1084-work/runs/hashes-$2.log 2>&1
echo "exit=$? $(date +%T)"; tail -3 ~/worktrees/t1091-work/tat-1084-work/runs/hashes-$2.log
