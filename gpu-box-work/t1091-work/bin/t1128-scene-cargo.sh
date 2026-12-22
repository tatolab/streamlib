#!/usr/bin/env bash
# Formats, tests and lints the Scene crate in the tat-1128 worktree.
set -u
cd ~/worktrees/streamlib/tat-1128/packages/tatolab-scene
cargo fmt
CARGO_BUILD_JOBS=4 cargo test --locked -q 2>&1 | grep -E "^test result|FAILED|panicked|error(\[|:)|^failures|---- " | head -60
echo "test exit=${PIPESTATUS[0]}"
CARGO_BUILD_JOBS=4 cargo clippy --locked --all-targets -q -- -D warnings 2>&1 | head -60
echo "clippy exit=${PIPESTATUS[0]}"
