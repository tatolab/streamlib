#!/usr/bin/env bash
# job.sh <name> <script.py> [args]: one GPU script under the shared lock; output dir jobs/<name> is its first argument. Rerun if CI starts.
set -u; S=~/worktrees/scratch/tat-1166; name=$1 script=$2; shift 2
export TMPDIR=~/worktrees/t66 HF_HUB_OFFLINE=1 TORCHINDUCTOR_CACHE_DIR=${TORCHINDUCTOR_CACHE_DIR:-$S/torch-cache}; mkdir -p $TMPDIR
PY=$S/runs/smoke/tat1166-4-locked/bench/tat1166-4-locked/project/.venv/bin/python
. ~/worktrees/t1091-work/bin/ci-gate.sh; exec 9>~/worktrees/t1091-work/gpu.lock
n=0; while :; do
  take_gpu_turn_and_lock || exit 75; out=$S/jobs/$name; [ -e $out ] && { echo "$out exists"; exit 3; }; mkdir -p $out
  { echo "start $(date '+%F %T')"; git -C ~/worktrees/tat-1166-gpu-sharing rev-parse HEAD; docker ps -q | wc -l; top -bn2 -d1 -w200 | awk '/^top -/{n++} n==2 && $1 ~ /^[0-9]+$/ && c++<6 {printf "%s %s%%; ", $12, $9}'; echo; nvidia-smi --query-gpu=pstate,clocks.sm,memory.used --format=csv,noheader; } > $out/beside.txt
  $PY $S/$script $out "$@" 9>&- > $out/out.txt 2>&1 & p=$!; ci=
  while kill -0 $p 2>/dev/null; do [ "$(runner_job)" = idle ] || { ci=1; echo "CI started"; kill -INT $p; sleep 5; kill -KILL $p 2>/dev/null; }; sleep 0.5; done
  wait $p; rc=$?; echo "end $(date '+%F %T') rc=$rc ci=${ci:-none}" | tee -a $out/beside.txt; flock -u 9; [ -n "$ci" ] || break; n=$((n+1)); mv $out $out-aside-$n
done; exit $rc
