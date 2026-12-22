#!/bin/bash
# The rehanded-slot test before and after its fix, many times on lavapipe with the CPU loaded.
A=~/worktrees/streamlib/tat-1114-flake; S=~/worktrees/scratch/tat-1114-flake; L=~/worktrees/scratch/tat-1154/lvp
F=$A/runtime/streamlib-engine/src/core/compiler/compiler_ops/subprocess_escalate/graphics/tests/a_pool_slot_a_completed_batch_held_is_rehanded_tests.rs
T=core::compiler::compiler_ops::subprocess_escalate::graphics::tests::a_pool_slot_a_completed_batch_held_is_rehanded_tests::a_slot_only_a_completed_batch_held_is_rehanded_to_its_producer
. ~/worktrees/t1091-work/bin/ci-gate.sh
cd $A
for v in original fixed; do
  cp $S/$v.rs $F
  ( flock 9; CARGO_BUILD_JOBS=4 nice -n 19 cargo nextest list -p streamlib-engine --lib --features streamlib-engine/hardware-tests --message-format json > $S/list-$v.json 2>$S/build-$v.log ) 9> $GPU_LOCK
  python3 -c "import json,sys; d=json.load(open('$S/list-$v.json')); print([v['binary-path'] for k,v in d['rust-suites'].items() if k=='streamlib-engine'][0])" > $S/bin-$v.txt; cp "$(cat $S/bin-$v.txt)" $S/engine-tests-$v; echo $S/engine-tests-$v > $S/bin-$v.txt
  echo "$v binary: $(cat $S/bin-$v.txt)"
done
cp $S/fixed.rs $F
( take_gpu_turn_and_lock || exit 75
  for v in original fixed; do
    B=$(cat $S/bin-$v.txt); fails=0; runs=0
    for i in $(seq 1 100); do
      # Load the CPU while four copies of the test run at once.
      pids=(); for j in 1 2 3 4 5 6 7 8; do ( VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L $B --exact $T > $S/run-$v-$i-$j.log 2>&1; echo $? > $S/rc-$v-$i-$j ) & pids+=($!); done
      wait "${pids[@]}"
      for j in 1 2 3 4 5 6 7 8; do runs=$((runs+1)); [ "$(cat $S/rc-$v-$i-$j)" = 0 ] || { fails=$((fails+1)); grep -m1 "rather than" $S/run-$v-$i-$j.log >> $S/failures-$v.txt; }; done
    done
    echo "$v: $fails failed of $runs"
  done ) 9> $GPU_LOCK
echo FLAKE-DONE
