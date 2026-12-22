#!/usr/bin/env bash
# Builds a Scene venv for the tat-1128 worktree at ~/worktrees/scratch/tat-1128/scene-venv.
set -u
W=~/worktrees/streamlib/tat-1128; V=~/worktrees/scratch/tat-1128/scene-venv
cd $W/packages/tatolab-scene
[ -d $V ] || { uv venv -q --python 3.12 $V && VIRTUAL_ENV=$V uv pip install -q pytest mypy typing_extensions -e ../../sdk/tatolab-sdk; }
CARGO_BUILD_JOBS=4 VIRTUAL_ENV=$V uvx maturin@1.9.6 develop -q --release
echo "maturin exit=$?"
