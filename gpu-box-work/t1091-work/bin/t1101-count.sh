#!/bin/bash
# Counts Scene Render's exportable image allocations with a temporary log line, then takes the line out.
WT=~/worktrees/streamlib/tat-1082; O=~/worktrees/scratch/tat-1101; cd $WT || exit 1; export CARGO_TARGET_DIR=$WT/target
. ~/worktrees/t1091-work/bin/ci-gate.sh
F=runtime/streamlib-engine/src/vulkan/rhi/device/vulkan_device/frame_allocation_within_the_device_memory_budget.rs
trap 'git checkout -q -- $F; git status --short; echo COUNTDONE' EXIT
python3 - "$F" <<'PY'
import sys
p=sys.argv[1]; s=open(p).read()
a="""        match allocation_source {
            #[cfg(target_os = "linux")]
            VmaFrameAllocationSource::ExportPool(export_pool) => {
                let memory_requirements =
                    self.memory_requirements_of_an_image_create_info(image_create_info)?;"""
assert s.count(a)==1, s.count(a)
line="""        let exported = !matches!(allocation_source, VmaFrameAllocationSource::DefaultAllocator);
        tracing::info!(exported, width = image_create_info.extent.width, height = image_create_info.extent.height, levels = image_create_info.mip_levels, layers = image_create_info.array_layers, format = image_create_info.format.as_raw(), usage = image_create_info.usage.bits(), site = frame_allocation_site, "T1101 image allocated");
"""
open(p,'w').write(s.replace(a,line+a))
PY
[ $? = 0 ] || exit 1
bash ~/worktrees/t1091-work/bin/t1082-build.sh > $O/build.log 2>&1; echo "build exit=$?"; tail -2 $O/build.log
( take_gpu_turn_and_lock || exit 75
timeout 900 $WT/target/debug/xtask stress-benchmark virtual-set-1080p --first-frames-within-seconds 300 --out $O/${1:-before} > $O/${1:-before}.log 2>&1; echo "run exit=$?" ) 9> $GPU_LOCK
