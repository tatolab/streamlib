#!/usr/bin/env bash
# part B on its committed HEAD in ~/worktrees/tat-1095: gates and graph tests per commit, then everything that counts on the tip
S=~/worktrees/scratch/tat-1095; W=~/worktrees/tat-1095; D=~/worktrees/tat-1095-draft; A=f9bb17f8; LOG=~/worktrees/logs/tat-1095-b
rm -f $S/chain8.done; end(){ echo "$*" > $S/chain8.done; exit; }
until command grep -q "^== rc" $LOG-467d410aa-graph.log 2>/dev/null; do sleep 5; done
[ -z "$(git -C $W status --short)$(git -C $D status --short)" ] || end dirty
H=$(git -C $W rev-parse --short=9 HEAD); L=$HOME/worktrees/scratch/tat-1154/lvp
LV="VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L"; V="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
N="cargo nextest run --locked --profile ci-synchronization-validation -p streamlib-engine --lib --no-fail-fast"
GR='test(render_graph) + test(pass_lowering) + test(pass_list) + test(pass_recording) + test(draws_sharing) + test(buffer_copy)'
# the tip first: a mistake there shows soonest
one(){ local h=${1:0:9} o
  # a commit before the rebase with the same tree has the same results
  for o in 4eae19953 95ada9f5c 0f4773d28 1c6fb05cf 467d410aa; do [ $(git -C $W rev-parse $o^{tree}) = $(git -C $W rev-parse $1^{tree}) ] && [ -e $LOG-$o-gate.log ] && h=$o; done
  [ -e $LOG-$h-gate.log ] || { git -C $D checkout -q --detach $1; TREE=$D BASE=$(git -C $W rev-parse $1~1) $S/build.sh b-$h-gate bash $S/gate.sh; }
  command grep -q "GATES fail=0" $LOG-$h-gate.log || end gate $h
  [ -e $LOG-$h-graph.log ] || { git -C $D checkout -q --detach $1; TREE=$D $S/build.sh b-$h-graph env $LV $V $N -E "$GR"; }
  command grep -q "^== rc=0" $LOG-$h-graph.log || end graph $h; }
one $(git -C $W rev-parse HEAD); touch $S/tip-gated-$H
for c in $(git -C $W rev-list --reverse $A..$H); do one $c; done
export TREE=$W
$S/build.sh b-$H-lvp env $LV $V $N
$S/build.sh b-$H-hw env $V $N --features streamlib-engine/hardware-tests
C=virtual-set-50-materials; P=two-scene-renders,$C-cubes-moving,$C-camera-orbiting
$S/build.sh b-$H-unit-hits bash $S/unit-of-tree.sh unit-hits $S/hits.py
bash $S/bench.sh hits-$H 1 $P hits=tat-1095=target/unit-hits
touch $S/hits-$H.done
( cd $S; ABORT=1 python3 revertsb.py > revb-$H.txt 2>&1 )
[ -z "$(git -C $W status --short)" ] || end dirty-after-reverts
$S/build.sh b-$H-pictures bash $S/pictures.sh
$S/build.sh b-$H-unit bash $S/unit-of-tree.sh unit-plain
U="main=tat-1095-main=target/unit-plain speed=tat-1095-a=target/unit-final b=tat-1095=target/unit-plain"
bash $S/bench.sh b-$H-cubes 8 $C-cubes-moving $U
bash $S/bench.sh b-$H 3 two-scene-renders,$C-camera-orbiting $U
end ok
