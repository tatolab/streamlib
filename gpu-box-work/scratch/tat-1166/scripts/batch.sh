#!/usr/bin/env bash
# batch.sh <list file>: lines "<name> <script.py> [args]", each its own process under the shared lock, output in jobs/<name>; a job CI overlaps runs again.
set -u; S=~/worktrees/scratch/tat-1166; cd $S; PY=$S/runs/smoke/tat1166-4-locked/bench/tat1166-4-locked/project/.venv/bin/python
export TMPDIR=~/worktrees/t66 HF_HUB_OFFLINE=1; mkdir -p $TMPDIR; eval "$(sed -n '/^others() /,/^  take_gpu_turn_and_lock; }/p' run.sh)"
. ~/worktrees/t1091-work/bin/ci-gate.sh; exec 9>~/worktrees/t1091-work/gpu.lock
while read -r name script args <&7; do [ -n "$name" ] || continue; n=0
  while :; do turn || exit 75; out=$S/jobs/$name; [ -e $out ] && { echo "$out exists"; exit 3; }; mkdir -p $out
    set -- $args; case $script in forms.py) export TORCHINDUCTOR_CACHE_DIR=$S/torch-cache/$1-$2-$3; [[ $name == *-r1 ]] && rm -rf "$TORCHINDUCTOR_CACHE_DIR"; mkdir -p $TORCHINDUCTOR_CACHE_DIR ;; esac
    { date '+%F %T'; top -bn1 -w200 | awk '$1 ~ /^[0-9]+$/ && c++<5 {printf "%s %s%%; ", $12, $9}'; echo; nvidia-smi --query-gpu=pstate,clocks.sm,memory.used --format=csv,noheader; } > $out/beside.txt
    a=$out; $PY $S/$script $a "$@" 9>&- 7<&- > $out/out.txt 2>&1 & p=$!; ci=; : "${seen_idle_since:=$(date +%s)}"
    while kill -0 $p 2>/dev/null; do [ "$(others)" = idle ] || { ci=$(others); seen_idle_since=; echo "CI started $(date +%T)"; kill -INT $p; sleep 5; kill -KILL $p 2>/dev/null; }; sleep 0.3; done
    wait $p; rc=$?; echo "$name end $(date +%T) rc=$rc ci=${ci:-none} $(tail -1 $out/out.txt | cut -c1-120)"; flock -u 9
    [ -n "$ci" ] || break; n=$((n+1)); mv $out $out-aside-$n
  done
  case $name in *export*|*build*) mv $out/*.onnx $out/*.engine engines/ 2>/dev/null ;; esac
done 7< "$1"; echo "== batch done"
