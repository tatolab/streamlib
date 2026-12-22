#!/usr/bin/env bash
cd ~/worktrees/scratch/tat-1166; until [ -e resume-1 ] || [ $(date +%s) -ge $(date -d '12:08' +%s) ]; do sleep 5; done; ls resume-1; date; sleep 60
./batch.sh lists/depth; ./batch.sh lists/segmentation; python3 pick.py; python3 comps.py
./run.sh g-r1 60 30 tat1166-1-no-ai tat1166-g-engine-build-beside; ./run.sh g-r2 60 30 tat1166-g-engine-build-beside tat1166-1-no-ai
X="tat1166-x-segmentation-eager tat1166-x-segmentation-compiled tat1166-x-depth-eager tat1166-x-depth-compiled"
./run.sh x-r1 60 45 $X; ./run.sh x-r2 60 45 $(echo $X | tr ' ' '\n' | tac)
sed -i '/^cd /s/; sleep 60//' set2.sh; ./set2.sh; echo "== all done"
