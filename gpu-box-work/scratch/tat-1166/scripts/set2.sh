#!/usr/bin/env bash
cd ~/worktrees/scratch/tat-1166; sleep 60
TAT1166_PLAIN_CONSTANTS=1 ./batch.sh lists/segcompile
./job.sh solo solo.py
R="tat1166-1-no-ai tat1166-a-i-unpaced tat1166-b-i-unpaced tat1166-c-i-unpaced tat1166-d-i-unpaced tat1166-f-two-c-unlocked tat1166-f-two-c-locked tat1166-b-iv-chunked tat1166-b-iv-chunked-anyway"
./run.sh two-r1 30 20 $R
./run.sh two-r2 30 20 $(echo $R | tr ' ' '\n' | tac)
./run.sh five-r1 60 30 tat1166-5-unpaced; ./run.sh five-r2 60 30 tat1166-5-unpaced
echo "== set2 done"
