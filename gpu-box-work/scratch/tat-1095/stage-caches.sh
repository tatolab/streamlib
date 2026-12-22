#!/usr/bin/env bash
# stage-caches.sh: the runtime unit's downloads and prebuilt drivers, from part B's tree, between two timed runs
exec 9>~/worktrees/t1091-work/gpu.lock; flock 9; cd ~/worktrees
for t in tat-1095-c tat-1095-which; do for c in linux_bundled_vulkan_driver_cache slang_compiler_cache runtime-unit-uv runtime-unit-code-checkers runtime-unit-carried-packages; do
  [ -e $t/target/$c ] || nice -n 19 ionice -c 3 cp -a tat-1095/target/$c $t/target/$c.part && mv $t/target/$c.part $t/target/$c; done; done
date
