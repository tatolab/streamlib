#!/usr/bin/env bash
# run.sh <tag> <seconds> <warm-up seconds> <project>...: one stress run each, in this order, each under the shared GPU lock.
# A run the CI runner starts during is stopped, put aside and run again in full.
set -u; S=~/worktrees/scratch/tat-1166 W=~/worktrees/tat-1166-gpu-sharing; tag=$1 secs=$2 warm=$3; shift 3
export TMPDIR=~/worktrees/t66; mkdir -p $TMPDIR $S/runs/$tag
. ~/worktrees/t1091-work/bin/ci-gate.sh; exec 9>~/worktrees/t1091-work/gpu.lock
export TAT1166_PICTURE_TRIGGER=$S/picture-wanted
stop_ours() { # $1: xtask's pid; stops it and what descends from it, by pid
  local all="$1" more; while :; do more=$(for p in $all; do ps -o pid= --ppid $p; done | tr -d ' ' | sort -u); new=$(comm -13 <(echo $all | tr ' ' '\n' | sort -u) <(echo "$more")); [ -n "$new" ] || break; all="$all $new"; done
  kill -INT $1 2>/dev/null; sleep 1; for p in $all; do kill -INT $p 2>/dev/null; done; sleep 10; for p in $all; do kill -KILL $p 2>/dev/null; done; }
others() { # what else is using the machine: a CI job, or a compiler of anybody's
  [ "$(runner_job)" = idle ] || { echo ci; return; }; pgrep -x 'rustc|cargo|cc1plus|nvcc' > /dev/null && { echo build; return; }; echo idle; }
no_build() { while pgrep -x 'rustc|cargo|cc1plus|nvcc' > /dev/null; do sleep 3; done; }
seen_idle_since= # epoch s since which this script has itself watched the CI runner be idle, every half second
turn() { while :; do no_build; turn_ || return; [ "$(others)" = idle ] && return 0; flock -u 9; done; }
turn_() { # the shared lock with the runner idle for 60 s: seen during the run before, else waited for
  if [ -n "$seen_idle_since" ] && [ $(( $(date +%s) - seen_idle_since )) -ge 60 ]; then
    resources_allow || return 75; sleep 2; if flock -w 5 9; then [ "$(runner_job)" = idle ] && return 0; flock -u 9; fi
  fi
  take_gpu_turn_and_lock; }
for project in "$@"; do again=0
  while :; do
    turn || { echo "no turn"; exit 75; }
    out=$S/runs/$tag/$project; [ -e $out ] && { echo "$out exists"; exit 3; }; mkdir -p $out; rm -f $TAT1166_PICTURE_TRIGGER
    unset TAT1166_QUEUE_PRIORITY; case $project in *-high) export TAT1166_QUEUE_PRIORITY=high ;; esac
    export TAT1166_COMPLETIONS_FILE=$out/completions.tsv
    { echo "start $(date '+%F %T') load $(cut -d' ' -f1-3 /proc/loadavg)"; echo "commit $(git -C $W rev-parse HEAD) diff $(cd $W; { git diff HEAD; git ls-files -o --exclude-standard | sort | xargs cat; } | sha256sum | cut -c1-12)"
      echo "docker ps: $(docker ps --format '{{.Names}} {{.Image}} {{.Status}}' | paste -sd';' | sed 's/^$/none/')"
      echo "top cpu: $(top -bn2 -d2 -w200 | awk '/^top -/{n++} n==2 && $1 ~ /^[0-9]+$/ && c++<6 {printf "%s %s%%; ", $12, $9}')"
      nvidia-smi --query-gpu=pstate,clocks.sm,temperature.gpu,utilization.gpu,memory.used --format=csv,noheader; } > $out/beside.txt 2>&1
    cat $out/beside.txt
    ( while :; do echo "$(date +%s) $(nvidia-smi --query-gpu=pstate,clocks.sm,utilization.gpu,temperature.gpu,power.draw --format=csv,noheader) load $(cut -d' ' -f1 /proc/loadavg) idle-ms $(gdbus call --session -d org.gnome.Mutter.IdleMonitor -o /org/gnome/Mutter/IdleMonitor/Core -m org.gnome.Mutter.IdleMonitor.GetIdletime 2>/dev/null)"; nvidia-smi pmon -c 1 -s um | grep -v '^#'; sleep 4; done > $out/watch.txt 2>&1 9>&- ) & watch=$!
    cd $W; nice -n 0 target/release/xtask stress-benchmark $project --runtime-unit target/unit-1166 --seconds $secs --warm-up-seconds $warm --out $out/bench 9>&- > $out/xtask.log 2>&1 & x=$!
    killer=; case $project in *-kill-mid*) python3 $S/kill.py a $out > $out/kill.log 2>&1 9>&- & killer=$! ;; *-kill-stuck) python3 $S/kill.py stuck $out > $out/kill.log 2>&1 9>&- & killer=$! ;; *-build-beside) nice -n 0 python3 $S/build_loop.py $out > $out/kill.log 2>&1 9>&- & killer=$! ;; esac
    ci=; : "${seen_idle_since:=$(date +%s)}"; while kill -0 $x 2>/dev/null; do [ "$(others)" = idle ] || { ci=$(others); seen_idle_since=; echo "CI started $(date +%T)"; stop_ours $x; }; sleep 0.5; done
    wait $x; rc=$?; [ -n "$killer" ] && { kill $killer 2>/dev/null; wait $killer; echo "kill.py ended $?" >> $out/kill.log; grep -q "NEW XID" $out/kill.log && { flock -u 9; echo "XID SEEN: stopping"; exit 9; }; }; kill $watch 2>/dev/null; wait $watch 2>/dev/null; rm -f $TAT1166_PICTURE_TRIGGER
    echo "end $(date '+%F %T') rc=$rc ci=${ci:-none}" | tee -a $out/beside.txt; flock -u 9
    [ -n "$ci" ] || { [ $rc = 0 ] || tail -5 $out/xtask.log; break; }
    again=$((again+1)); mv $out $out-aside-$again; [ -z "$killer" ] || kill $killer 2>/dev/null
  done
done; echo "== done"
