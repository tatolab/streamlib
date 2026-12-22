#!/usr/bin/env bash
# bench.sh <tag> <rounds> <projects,comma> <label=tree=unit>...: stress runs alternating between units, quiet box, GPU lock, own test roots.
# Before each run it records the containers and the top CPU users. A run the CI runner started during is kept aside and run again.
set -u; S=~/worktrees/scratch/tat-1095; tag=$1 rounds=$2 projects=${3//,/ }; shift 3
log=~/worktrees/logs/tat-1095-bench-$tag.log; [ -e "$log" ] && { echo used >&2; exit 3; }
export TMPDIR=~/worktrees/t95; mkdir -p $TMPDIR $S/bench
. ~/worktrees/t1091-work/bin/ci-gate.sh
exec 9>~/worktrees/t1091-work/gpu.lock
{ for r in $(seq $rounds); do for spec in "$@"; do IFS== read -r label tree unit <<<"$spec"; again=0
  while :; do
    take_gpu_turn_and_lock || exit 75
    out=$S/bench/$tag/$label-$r; mkdir -p $out
    echo "== $(date '+%F %T') $label run $r HEAD $(git -C ~/worktrees/$tree rev-parse --short HEAD) changed $(git -C ~/worktrees/$tree status --short | wc -l) load $(cut -d' ' -f1-3 /proc/loadavg) ci $(runner_job)"
    echo "docker ps: $(docker ps --format '{{.Names}} {{.Image}} {{.Status}}' | paste -sd';' | sed 's/^$/none/')"
    echo "top cpu: $(top -bn2 -d2 -w200 | awk '/^top -/{n++} n==2 && $1 ~ /^[0-9]+$/ && c++<5 {printf "%s %s%%; ", $12, $9}')"
    cd ~/worktrees/tat-1095-main; $S/xtask-short-root stress-benchmark $projects --checkout ~/worktrees/$tree --runtime-unit $unit --out $out 9>&-
    rc=$?; after=$(runner_job); echo "== rc=$rc $(date +%T) ci-after $after"; flock -u 9
    [ "$after" = idle ] && break
    again=$((again+1)); mv $out $S/bench/$tag/aside-$label-$r-$again; echo "== put aside: the CI runner started during it"
  done
done; done; echo "== done"; } > $log 2>&1
