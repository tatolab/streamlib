#!/usr/bin/env bash
# run_video.sh TREE NAME RELAY_URL WARM_UP_S CAPTURE_S : the orbit project with its encoder sent to
# the relay, on TREE's runtime unit under a machine root of its own; reads CAPTURE_S seconds of
# Scene Render's encoded `render` once WARM_UP_S seconds passed after its first frame.
set -u
tree=$1; name=$2; relay=$3; warm=$4; capture=$5
V=~/worktrees/t1091-work/tat-1084-work/video
R=~/worktrees/streamlib/$tree
TEMPLATE=~/worktrees/t1091-work/tat-1084-work/runs/new-50-moving/virtual-set-50-materials-moving/project
until ! pgrep -x cargo-nextest >/dev/null && ! pgrep -x xtask >/dev/null && ! pgrep -x stress-benchmar >/dev/null; do sleep 5; done
out=$V/$name; rm -rf $out; mkdir -p $out
python3 $V/make_project.py $tree $out/project "$relay" $TEMPLATE
root=$(mktemp -d /tmp/tl-XXXXXX); port=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
export TATOLAB_TEST_MACHINE_ROOT=$root TATOLAB_TEST_LOOPBACK_HTTP_PORT=$port STREAMLIB_LOG_ROTATE_BYTES=0 CARGO_TARGET_DIR=$R/target/video-venv
unset TMPDIR
echo "root=$root start $(date +%T)" > $out/run.txt
$R/target/tatolab-runtime/bin/tatolabd > $out/tatolabd.log 2>&1 &
d=$!
until $R/target/tatolab-runtime/bin/tatolab projects >/dev/null 2>&1; do sleep 1; done
$R/target/tatolab-runtime/bin/tatolab open --dir $out/project >> $out/run.txt 2>&1
until grep -q "Scene Render drew a frame" $out/tatolabd.log; do sleep 2; if ! kill -0 $d 2>/dev/null; then echo "tatolabd ended" >> $out/run.txt; exit 1; fi; done
echo "first frame $(date +%T)" >> $out/run.txt
sleep $warm
echo "read from $(date +%s.%N)" >> $out/run.txt
$R/../tat-1083/target/release/tatolab-read-track "$relay" "tat1084-$tree.hang" render --count 100000 --wait-at-most $capture --catalog-wait-at-most 5 --out $out/track > $out/read-track.log 2>&1
echo "read-track exit=$? to $(date +%s.%N)" >> $out/run.txt
$R/target/tatolab-runtime/bin/tatolab rm --dir $out/project >> $out/run.txt 2>&1
sleep 3
kill -INT $d; for i in $(seq 1 30); do kill -0 $d 2>/dev/null || break; sleep 1; done
kill -0 $d 2>/dev/null && echo "tatolabd still running after 30 s" >> $out/run.txt
wait $d; echo "tatolabd exit=$? $(date +%T)" >> $out/run.txt
rm -rf $root
