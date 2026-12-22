#!/usr/bin/env bash
# attach.sh ROOT_PID OUT_PREFIX DELAY_SECONDS WINDOW_SECONDS  (ROOT_PID: the pytest or xtask that starts tatolabd)
# Waits for tatolabd, waits DELAY seconds once a python helper under it exists,
# then straces every python helper under it for WINDOW seconds.
set -u
root=$1; out=$2; delay=$3; window=$4
descendants() { local p; for p in $(ps -o pid= --ppid "$1"); do echo "$p"; descendants "$p"; done; }
find_tatolabd() { for p in $(descendants "$root"); do [ "$(cat /proc/$p/comm 2>/dev/null)" = tatolabd ] && echo "$p"; done | head -1; }
until tatolabd_pid=$(find_tatolabd) && [ -n "$tatolabd_pid" ]; do sleep 0.5; done
helpers() { for p in $(descendants "$tatolabd_pid"); do c=$(cat /proc/$p/comm 2>/dev/null); case "$c" in python*|tatolab-node*) { grep -qa -- "_node_interpreter_bootstrap" /proc/$p/cmdline 2>/dev/null && ! grep -qa -- "--describe" /proc/$p/cmdline 2>/dev/null; } && echo "$p";; esac; done; }
until [ -n "$(helpers)" ]; do sleep 0.5; done
sleep "$delay"
until pids=$(helpers) && [ -n "$pids" ]; do sleep 0.2; done
: > "$out.helpers"
for p in $pids; do
  echo "$p $(cat /proc/$p/comm) $(tr '\0' ' ' < /proc/$p/cmdline | cut -c1-300)" >> "$out.helpers"
  ls /proc/$p/task >> "$out.tasks.$p"
done
args=(); for p in $pids; do args+=(-p "$p"); done
timeout -s INT "$window" strace -f -yy -s 400 -tt -e trace=read,write,readv,writev,sendto,sendmsg,recvfrom,recvmsg,poll,ppoll,epoll_wait,epoll_pwait "${args[@]}" -o "$out.strace" 2>"$out.strace.err"
echo "strace done for: $pids" >> "$out.helpers"
