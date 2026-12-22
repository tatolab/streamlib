#!/usr/bin/env bash
# check-public.sh <file>...: anything in a file to be published that must not be there
grep -nIiE "/home/|$(hostname)|$(whoami)|[A-Za-z0-9._+-]+@[A-Za-z0-9-]+\.[a-z]+|claude-?(opus|sonnet|haiku|fable)|\b(opus|sonnet|haiku|fable)\b" "$@" | cut -c1-200 && exit 1; echo clean
