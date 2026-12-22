#!/usr/bin/env bash
# chainc.sh: part C's checks on its committed tip in ~/worktrees/tat-1095-c, each command under the GPU lock, then ec5b80afd's one run.
# STAGES="..." runs only those. A stage named in chainc.off (one a line) is skipped, read just before it starts. DRY=1 prints and checks, and runs nothing.
# A failed gate or graph test ends part C; every other result is recorded and it goes on.
S=~/worktrees/scratch/tat-1095; WT=$HOME/worktrees; W=$WT/tat-1095-c; D=$WT/tat-1095-draft; P2=$WT/tat-1095; B=c9ff60ece; LOG=$WT/logs/tat-1095-c; DRY=${DRY:-}
ALL="gates graphs layer full-hw full-lvp questions-hw questions-lvp pictures-hw pictures-lvp reverts stress bench speed ec5b80afd"
H=$(git -C $W rev-parse --short=9 HEAD); L=$WT/scratch/tat-1154/lvp; OUT=$S/chainc-$H.txt; missing=0
COMMITS="$H $(git -C $W rev-list --reverse $B..$H~1 | cut -c1-9 | paste -sd' ')"
ASKED="$(git -C $W rev-list --reverse $B..$H~2 | cut -c1-9 | paste -sd' ') $H" # the tip differs from the commit before it only in a test
note(){ if [ $DRY ]; then echo "  # $*"; else echo "$(date '+%F %T') $*" >> $OUT; fi; }
end(){ note "$*"; exit; }
need(){ local p; for p in "$@"; do [ -e "$p" ] || { missing=$((missing+1)); echo "  MISSING $p"; }; done; }
must(){ local what=$1; shift; "$@" > /dev/null 2>&1 || { missing=$((missing+1)); echo "  FAILS   $what"; }; }
unused(){ [ ! -e "$1" ] || { missing=$((missing+1)); echo "  IN USE  $1"; }; }
do_it(){ if [ $DRY ]; then echo "  \$ $*"; else "$@"; fi; }
clean(){ local t; for t in $W $D $P2; do [ -z "$(git -C $t status --short)" ] || end "changed files in $t: stopped before $1"; done; }
LV="VK_DRIVER_FILES=$L/lvp_icd.x86_64.json LD_LIBRARY_PATH=$L"; Y=STREAMLIB_VULKAN_SYNC_VALIDATION=1; V="$Y STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
NX="cargo nextest run --locked -p streamlib-engine --lib --no-fail-fast"; PR="--profile ci-synchronization-validation"; HW="--features streamlib-engine/hardware-tests"
GR='test(render_graph) + test(pass_lowering) + test(pass_list) + test(pass_recording) + test(draws_sharing) + test(attachment_load_and_store_ops) + test(one_compile) + test(an_export_left) + test(vulkan_graphics_kernel) + test(vulkan_offscreen_compositor) + test(vulkan_command_recorder) + test(depth_tested)'
run(){ local n=$1; shift # run <log> <cmd...> in $TREE
  if [ $DRY ]; then echo "  [${TREE##*/}] c-$n: $*"; unused $LOG-$n.log; need $TREE/target/slang_compiler/libslang-compiler.so; return; fi
  [ -e $LOG-$n.log ] || $S/build.sh c-$n "$@"; note "$n: $(command grep -aE '^GATES|Summary|^== rc|^error' $LOG-$n.log | tail -n 3 | paste -sd' ')"; }
passed(){ [ $DRY ] || command grep -q "$2" $LOG-$1.log || end "$3"; }
at(){ do_it git -C $D checkout -q --detach $1 || end "no checkout of $1"; }
builds_a_unit(){ local c; for c in linux_bundled_vulkan_driver_cache slang_compiler_cache runtime-unit-uv runtime-unit-code-checkers runtime-unit-carried-packages; do need $1/target/$c; done; }
revert(){ if [ $DRY ]; then echo "  \$ revertsc.py $*"; must "revertsc.py patterns: $*" env CHECK=1 python3 $S/revertsc.py "$@"; else python3 $S/revertsc.py "$@"; fi; }
names(){ python3 -c "import re;print(*[n for n in re.findall(r\"^'(c-\w+)'\",open('$S/revertsc.py').read(),re.M) if n!='c-heuristicoff'])"; }
[ $DRY ] || [ -n "${NOWAIT:-}" ] || until [ -e $WT/scratch/tat-1166/all.done ]; do sleep 5; done
if [ $DRY ]; then
  echo "tip $H, commits $COMMITS, asked on $ASKED"; need $S/{build.sh,gate.sh,run.sh,w.sh,revertc.sh,bench.sh,unit-of-tree.sh,pictures-c.sh,which-c.sh,stress-pictures.sh,stress-compare-c.py,speedc.sh,benchread.py,xtask-short-root} $WT/t1091-work/bin/ci-gate.sh $WT/t1091-work/gpu.lock $L/{lvp_icd.x86_64.json,libvulkan.so.1,libvulkan_lvp.so} $(sed -n 's/.*"library_path": *"\([^"]*\)".*/\1/p' $L/lvp_icd.x86_64.json | sed "s#^\./#$L/#;s#^\([^/]\)#$L/\1#")
  for x in cargo cargo-nextest uv docker flock rsync; do must "command $x" command -v $x; done
  for x in build gate run w revertc bench unit-of-tree pictures-c which-c stress-pictures speedc; do must "bash -n $x.sh" bash -n $S/$x.sh; done
  for x in build run w revertc; do [ -x $S/$x.sh ] || { missing=$((missing+1)); echo "  NOT EXECUTABLE $x.sh"; }; done
  for c in $COMMITS; do must "$c in the draft tree" git -C $D cat-file -e $c^{commit}; done
  for p in ci-synchronization-validation ci-the-validation-layer-reports-an-error; do must "nextest profile $p" grep -q "^\[profile.$p\]" $W/.config/nextest.toml; done
fi
[ $(git -C $P2 rev-parse --short=9 HEAD) = $B ] || end "part B's tree is not at $B"
for stage in ${STAGES:-$ALL}; do
  if command grep -qx "$stage" $S/chainc.off 2>/dev/null; then note "== $stage: switched off"; continue; fi
  export TREE=$W; clean $stage; note "== $stage"; case $stage in
  gates) export TREE=$D; [ $DRY ] && need $D/target/{tools,lint-config}; for c in $COMMITS; do at $c; BASE=$(git -C $W rev-parse $c~1) run $c-gate bash $S/gate.sh; passed $c-gate "GATES fail=0" "gate failed on $c"; done ;;
  graphs) export TREE=$D; for c in $COMMITS; do at $c; run $c-graph env $LV $V $NX $PR $HW -E "$GR"; passed $c-graph "^== rc=0" "graph tests failed on $c"; done ;;
  layer) R="--profile ci-the-validation-layer-reports-an-error --success-output immediate"
    run $H-layer-hw env $Y $NX $R $HW; run $H-layer-lvp env $LV $Y $NX $R $HW
    for d in hw lvp; do
      [ $DRY ] || note "$d: tests that skipped themselves: $(command grep -ac 'Skipping' $LOG-$H-layer-$d.log)"
      X=; [ $d = lvp ] && X=$LV; if [ $DRY ]; then echo "  with ${X:-the 3090}:"; revert c-heuristicoff; unused $LOG-$H-heuristicoff-$d.log; continue; fi
      env $X python3 $S/revertsc.py c-heuristicoff > $S/heuristicoff-$H-$d.txt 2>&1; mv $WT/logs/tat-1095-revert-c-heuristicoff.log $LOG-$H-heuristicoff-$d.log; note "heuristicoff $d: $(paste -sd' ' $S/heuristicoff-$H-$d.txt | cut -c1-500)"; done ;;
  full-hw) run $H-hw env $V $NX $PR $HW ;;
  full-lvp) run $H-lvp env $LV $V $NX $PR ;;
  questions-*) d=${stage#questions-}; [ $DRY ] && { need $S/which/a_producer_and_its_consumer_in_one_compile_tests.rs $S/which/a_link_never_joins_one_compile_tests.rs $D/target/slang_compiler/libslang-compiler.so
      for c in $ASKED; do unused $WT/logs/tat-1095-c-which-$c-$d.log; for m in core/compiler/compiler_ops/subprocess_escalate/graphics/tests core/runtime/projects_loaded_in_this_runtime/project_step_coordinator/waves; do must "$c has $m/mod.rs" git -C $W cat-file -e $c:runtime/streamlib-engine/src/$m/mod.rs; done; done; }
    do_it bash $S/which-c.sh $d $ASKED; [ $DRY ] || for c in $ASKED; do note "$c $d: $(command grep -aE 'Summary|^error|SYNC-HAZARD' $WT/logs/tat-1095-c-which-$c-$d.log | sort -u | head -4 | paste -sd' ')"; done ;;
  pictures-*) d=3090; [ $stage = pictures-lvp ] && d=lavapipe; [ $DRY ] && builds_a_unit $W; run $H-$stage bash $S/pictures-c.sh $d ;;
  reverts) if [ $DRY ]; then revert $(names); else ABORT=1 python3 $S/revertsc.py $(names) > $S/revc-$H.txt 2>&1; note "reverts: $(command grep -c '^# ' $S/revc-$H.txt) run, $(command grep -cE '^# .* failed' $S/revc-$H.txt) red"; fi ;;
  stress) [ $DRY ] && { builds_a_unit $W; need $S/stress-pictures/{stepped_stress_probes,test_stepped_stress_pictures}.py $S/pictures-out/{camera-orbiting,cubes-moving}-{b1,b2}/pictures.json; for x in {camera-orbiting,cubes-moving}-{c1,c2}; do unused $S/pictures-out/$x; done; }
    run $H-stress-c1 bash $S/stress-pictures.sh c1; run $H-stress-c2 bash $S/stress-pictures.sh c2; if [ $DRY ]; then echo "  \$ stress-compare-c.py"; else python3 $S/stress-compare-c.py > $S/stress-compare-c-$H.txt 2>&1; fi ;;
  bench) U="b=tat-1095=target/unit-plain c=tat-1095-c=target/unit-plain"; [ $DRY ] && { builds_a_unit $W; need $P2/target/unit-plain $WT/tat-1095-main/target/slang_compiler; unused $WT/logs/tat-1095-bench-c-$H.log; unused $S/bench/c-$H; for x in two-scene-renders virtual-set-50-materials-cubes-moving; do need $W/tests/project-on-runtime/stress-projects/$x.comp.json $P2/tests/project-on-runtime/stress-projects/$x.comp.json; done; }
    run $H-unit bash $S/unit-of-tree.sh unit-plain; passed $H-unit "^== rc=0" "part C's unit failed to build"
    do_it bash $S/bench.sh c-$H 5 two-scene-renders,virtual-set-50-materials-cubes-moving $U; [ $DRY ] || note "bench: $(tail -n 1 $WT/logs/tat-1095-bench-c-$H.log)" ;;
  speed) [ $DRY ] && for t in $W $P2; do must "the measurement in $t" git -C $t grep -q "fn a_helpers_wait_for_its_tick_answer_on_and_off_the_beat_is_measured"; need $t/target/slang_compiler/libslang-compiler.so; done
    run $H-speed-debug bash $S/speedc.sh; run $H-speed-release bash $S/speedc.sh --release ;;
  ec5b80afd) c=ec5b80afd; T=$WT/tat-1095-which; [ $DRY ] && { builds_a_unit $T; need $T/target/slang_compiler/libslang-compiler.so $WT/tat-1095-a/target/unit-final $P2/target/unit-plain; unused $WT/logs/tat-1095-gputime-unit-$c.log; unused $WT/logs/tat-1095-bench-gputime-$c.log; must "clean $T" test -z "$(git -C $T status --short)"; }
    do_it git -C $T checkout -q --detach $c; TREE=$T do_it $S/build.sh gputime-unit-$c bash $S/unit-of-tree.sh unit-$c
    do_it bash $S/bench.sh gputime-$c 1 virtual-set-50-materials-cubes-moving a=tat-1095-a=target/unit-final $c=tat-1095-which=target/unit-$c b=tat-1095=target/unit-plain; do_it touch $S/gputime.done ;;
  *) end "no stage $stage" ;;
esac; done
[ $DRY ] && { echo "MISSING OR FAILING: $missing"; exit $((missing>0)); }
end done
