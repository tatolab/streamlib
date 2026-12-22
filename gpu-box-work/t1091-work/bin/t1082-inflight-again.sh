#!/bin/bash
until grep -q "^xtask tests exit" /tmp/claude-1000/-home-USER-Repositories-tatolab-streamlib/a345cdc1-de05-4a9d-9f32-18079920364a/tasks/baps8bl3k.output; do sleep 3; done
bash ~/worktrees/t1091-work/bin/t1082-inflight.sh; grep -aE "panicked|FAIL|^error" -A4 ~/worktrees/scratch/tat-1082/inflight.log | cut -c1-400 | head -20
