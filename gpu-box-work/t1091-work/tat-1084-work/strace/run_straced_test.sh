#!/usr/bin/env bash
# run_straced_test.sh NAME PYTEST_K : runs one frame-program test with every helper straced.
set -u
name=$1; k=$2
S=~/worktrees/t1091-work/tat-1084-work/strace
until ! pgrep -x cargo-nextest >/dev/null && ! pgrep -x stress-benchmar >/dev/null && ! pgrep -x xtask >/dev/null; do sleep 5; done
echo "started $(date +%T)" > $S/$name.when
cd ~/worktrees/streamlib/${WT:-tat-1083}/tests/project-on-runtime
unset TMPDIR
UV_FIND_LINKS=~/worktrees/t1091-work/tat-1084-work/sdk-dist-after timeout 900 .venv/bin/pytest -v test_scene_render_frame_program.py -k "$k" -p no:cacheprovider > $S/$name.pytest.log 2>&1 &
pytest_pid=$!
$S/attach.sh $pytest_pid $S/$name 2 300 &
wait $pytest_pid; echo "pytest exit=$?" >> $S/$name.when
wait
