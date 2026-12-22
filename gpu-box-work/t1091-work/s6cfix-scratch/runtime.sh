#!/usr/bin/env bash
cd ~/worktrees/streamlib/t1091s6cfix
S=~/worktrees/t1091-work/s6cfix-scratch
export UV_CACHE_DIR=$PWD/target/uv-cache
cargo xtask build-runtime --machine-directories-under-a-test-root > $S/build-runtime.log 2>&1; echo "build-runtime exit $?"
rm -rf target/sdk-dist && uv build -q --wheel --out-dir target/sdk-dist sdk/tatolab-sdk && rm -rf sdk/tatolab-sdk/build
export UV_FIND_LINKS=$PWD/target/sdk-dist
cd tests/project-on-runtime && uv sync -q --frozen --reinstall-package tatolab-scene --reinstall-package tatolab-sdk; echo "sync exit $?"
while pgrep -x cargo-nextest >/dev/null; do sleep 15; done
.venv/bin/pytest -q -rf test_scene_render_frame_program.py 2>&1 | grep -E "^FAILED|^E  |passed|failed" | head
echo DONE
