#!/usr/bin/env bash
# revert.sh <name> <file> <python-expr old> <new> <filter>: break, test, restore from copy, touch
name=$1 f=~/worktrees/tat-1095-c/runtime/streamlib-engine/src/$2 old=$3 new=$4 filter=$5
keep=~/worktrees/scratch/tat-1095/revert-keep-$name; cp "$f" "$keep"
OLD="$old" NEW="$new" python3 - "$f" <<'P' || { cp "$keep" "$f"; exit 1; }
import os,sys
p=sys.argv[1]; s=open(p).read(); o=os.environ['OLD']
assert s.count(o)==1,(s.count(o))
open(p,'w').write(s.replace(o,os.environ['NEW']))
P
TREE=$HOME/worktrees/tat-1095-c ~/worktrees/scratch/tat-1095/w.sh "revert-$name" env ${ENVV:-X=1} cargo nextest run --locked -p streamlib-engine --lib --no-fail-fast ${FEAT:-} -E "$filter"
until grep -q "^== rc\|^no turn" ~/worktrees/logs/tat-1095-revert-$name.log 2>/dev/null; do sleep 3; done
cp "$keep" "$f"; touch "$f"; rm "$keep"
grep -E "^error|Summary|unsound|panicked" ~/worktrees/logs/tat-1095-revert-$name.log | cut -c1-260 | sort -u | head -12
