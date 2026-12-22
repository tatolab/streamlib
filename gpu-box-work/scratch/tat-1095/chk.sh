#!/usr/bin/env bash
# chk.sh <log> : clippy of the engine's lib and tests in $TREE
~/worktrees/scratch/tat-1095/build.sh $1 cargo clippy --locked --no-deps -p streamlib-engine --lib --tests --features hardware-tests -- -D warnings -A clippy::disallowed_macros
