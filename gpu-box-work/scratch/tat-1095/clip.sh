#!/usr/bin/env bash
~/worktrees/scratch/tat-1095/w.sh chk-$1 cargo clippy --locked -p streamlib-engine --no-deps --lib --tests -- -A clippy::disallowed_macros -D warnings
grep -E "^(error|warning)" -A14 ~/worktrees/logs/tat-1095-chk-$1.log | head -${2:-150}
