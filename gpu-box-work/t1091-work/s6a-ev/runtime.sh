#!/bin/bash
cd ~/tat-1029/t1091s6a || exit 1
EV=/tmp/claude-1000/t1091/s6a-ev
export CARGO_TARGET_DIR=$PWD/target
SV="STREAMLIB_VULKAN_SYNC_VALIDATION=1 STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1"
echo "code under test: $(git rev-parse --short HEAD)"
cd tests/project-on-runtime && uv sync -q --frozen --group rig > $EV/sync.log 2>&1; echo "sync exit=$?"
for t in test_frame_program.py test_scene_render_stepped_pictures.py test_picture_read_before_drawn.py test_kernel_dispatch_batch.py test_core_nodes_color_grade.py test_compute_kernel.py test_ocio_transform.py test_texture_ring_producer.py test_mesh_draw.py test_graphics_kernel.py; do env UV_FIND_LINKS=$EV/sdk-dist $SV .venv/bin/pytest -q -rfEs --basetemp=$EV/pytest-$t $t > $EV/$t.log 2>&1; echo "$t exit=$? $(tail -1 $EV/$t.log)"; done
rm -rf .venv
