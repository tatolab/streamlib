#!/bin/bash
WT=~/worktrees/streamlib/tat-1082; O=~/worktrees/scratch/tat-1082; cd $WT || exit 1; export CARGO_TARGET_DIR=$WT/target
. ~/worktrees/t1091-work/bin/ci-gate.sh
F=packages/tatolab-scene/python/tatolab/scene/scene_render_timings.py
cat >> $F <<'PY'


import gc as _gc, json as _json, os as _os, time as _time
_began = [0]
def _timed(phase, info):
    if phase == "start":
        _began[0] = _time.monotonic_ns()
    else:
        with open(_os.path.expanduser(f"~/worktrees/scratch/tat-1082/gc-{_os.getpid()}.jsonl"), "a") as out:
            out.write(_json.dumps({"at": _time.time_ns(), "gen": info["generation"], "ms": (_time.monotonic_ns() - _began[0]) / 1e6}) + "\n")
_gc.callbacks.append(_timed)
PY
rm -f $O/gc-*.jsonl
( take_gpu_turn_and_lock || exit 75
timeout 900 $WT/target/debug/xtask stress-benchmark virtual-set-1080p --first-frames-within-seconds 300 --out $O/gc-run > $O/gc-run.log 2>&1; echo "gc run exit=$?" ) 9> $GPU_LOCK
git checkout -q -- $F; git status --short; echo GCDONE
