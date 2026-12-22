#!/usr/bin/env bash
# which.sh <commit>...: whether a producer and consumer in one compile read and copy right, by the same two test files on each commit
S=~/worktrees/scratch/tat-1095; export TREE=~/worktrees/tat-1095-which; L=$HOME/worktrees/scratch/tat-1154/lvp
T=runtime/streamlib-engine/src/core/compiler/compiler_ops/subprocess_escalate/graphics/tests; W=runtime/streamlib-engine/src/core/runtime/projects_loaded_in_this_runtime/project_step_coordinator/waves
E='test(a_producer_and_its_consumer_in_one_compile) + test(a_link_never_joins_one_compile) + test(each_depth_collects_its_own_ticks) + test(an_import_s_generation_is_rechecked)'
clean() {
  git -C "${TREE:?}" checkout -q -- "${T:?}"/mod.rs "${W:?}"/mod.rs
  rm -f "${TREE:?}"/"${T:?}"/a_producer_and_its_consumer_in_one_compile_tests.rs "${TREE:?}"/"${W:?}"/a_link_never_joins_one_compile_tests.rs
}
for c in "$@"; do
  h=$(git -C $TREE rev-parse --short=9 "$c^{commit}"); clean; git -C $TREE checkout -q --detach $h || exit 1
  cp $S/which/a_producer_and_its_consumer_in_one_compile_tests.rs $TREE/$T/; cp $S/which/a_link_never_joins_one_compile_tests.rs $TREE/$W/
  echo "mod a_producer_and_its_consumer_in_one_compile_tests;" >> $TREE/$T/mod.rs; printf '#[cfg(test)]\nmod a_link_never_joins_one_compile_tests;\n' >> $TREE/$W/mod.rs
  $S/build.sh which-$h-lvp env VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L STREAMLIB_VULKAN_SYNC_VALIDATION=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast --success-output immediate -E "$E"
  $S/build.sh which-$h-hw env STREAMLIB_VULKAN_SYNC_VALIDATION=1 cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --features hardware-tests --no-fail-fast --success-output immediate -E "$E"
  clean; touch $S/which-$h.done
done
