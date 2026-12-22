#!/bin/bash
WT=$1; N=$2; cd $WT || exit 1
until grep -q "VERIFY DONE" $WT/target/ev/sweeps/summary.txt 2>/dev/null; do sleep 60; done
EV=$WT/target/ev; SV="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
cd tests/project-on-runtime && uv sync -q --frozen --group rig > $EV/rerun-sync.log 2>&1
for i in $(seq 1 $N); do while pgrep -x cargo-nextest >/dev/null; do sleep 20; done; env UV_FIND_LINKS=$EV/sdk-dist $SV .venv/bin/pytest -q -rfEs --basetemp=$EV/pytest-rerun-$i test_scene_render_stepped_pictures.py > $EV/stepped-rerun-$i.log 2>&1; echo "run $i exit=$? $(tail -1 $EV/stepped-rerun-$i.log)"; done
rm -rf .venv; echo "RERUN DONE"
