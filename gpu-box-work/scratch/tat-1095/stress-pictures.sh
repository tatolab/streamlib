#!/usr/bin/env bash
# stress-pictures.sh <label>: in $PWD's tree, its release runtime, then both stress scenes' stepped pictures on the 3090
set -u; WT=$PWD; EV=$WT/target/ev; mkdir -p $EV; P=$WT/tests/project-on-runtime
cargo xtask build-runtime --release --machine-directories-under-a-test-root > $EV/build-runtime.log 2>&1 || { tail -n 20 $EV/build-runtime.log; exit 1; }
rm -rf $EV/sdk-dist; uv build -q --wheel --out-dir $EV/sdk-dist sdk/tatolab-sdk || exit 1
cp ~/worktrees/scratch/tat-1095/stress-pictures/*.py $P/
cd $P; UV_LINK_MODE=copy uv sync -q --frozen --group rig && PICTURES_LABEL=$1 UV_FIND_LINKS=$EV/sdk-dist .venv/bin/pytest -v -rfEs -p no:cacheprovider --basetemp=$EV/pytest-stress test_stepped_stress_pictures.py; rc=$?
rm -f $P/test_stepped_stress_pictures.py $P/stepped_stress_probes.py; exit $rc
