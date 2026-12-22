#!/usr/bin/env bash
# pictures.sh: build the runtime unit under a test root, then the stepped pictures on the 3090 and on lavapipe.
set -u
WT=$PWD; EV=$WT/target/ev; mkdir -p $EV
cargo xtask build-runtime --machine-directories-under-a-test-root > $EV/build-runtime.log 2>&1; rc=$?; echo "build-runtime exit=$rc"; [ $rc = 0 ] || { tail -20 $EV/build-runtime.log; exit $rc; }
rm -rf $EV/sdk-dist; uv build -q --wheel --out-dir $EV/sdk-dist sdk/tatolab-sdk || exit 1
cd tests/project-on-runtime; UV_LINK_MODE=copy uv sync -q --frozen --group rig || exit 1
SV="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
L=$HOME/worktrees/scratch/tat-1154/lvp; bad=0
for d in 3090 lavapipe; do
  X=; [ $d = lavapipe ] && X="VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L"
  env $X $SV UV_FIND_LINKS=$EV/sdk-dist .venv/bin/pytest -v -rfEs -p no:cacheprovider --basetemp=$EV/pytest-$d -W error::UserWarning ${T:-test_scene_render_stepped_pictures.py} > $EV/pictures-$d.log 2>&1; rc=$?
  echo "pictures $d exit=$rc $(tail -1 $EV/pictures-$d.log)"; [ $rc = 0 ] || { bad=1; grep -E "^E " $EV/pictures-$d.log | head -20; }
done
exit $bad
