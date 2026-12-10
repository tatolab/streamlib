# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Python node reads a 16-bit float picture another node drew, through its CPU door.

Scene Render's `scene_linear` and a Colour transform's output are `rgba16_float` slots of a ring
with render-attachment usage. Where the device offers no render-target DRM modifier for that
format, as NVIDIA's EGL does not, the slot crosses to another process as an OPAQUE_FD image;
before, it stayed unimportable and every CPU read raised.
"""

import pytest

import float_picture_cpu_read_streams
from float_picture_cpu_read_probes import DRAWN_COLOUR, FRAMES_READ, PICTURE_HEIGHT, PICTURE_WIDTH
from test_mip_chain_floor import run_probe


@pytest.mark.requires_gpu
def test_a_float_picture_another_node_drew_reads_on_the_cpu(start_tatolabd_running_stream):
    observed = run_probe(
        start_tatolabd_running_stream,
        float_picture_cpu_read_streams.a_float_picture_read_on_the_cpu_by_another_node,
    )

    assert "failure" not in observed, observed.get("failure")
    assert len(observed["frames"]) == FRAMES_READ, observed
    for frame in observed["frames"]:
        assert frame["dtype"] == "float16" and frame["shape"] == [PICTURE_HEIGHT, PICTURE_WIDTH, 4], frame
        assert frame["top_left"] == list(DRAWN_COLOUR) and frame["bottom_right"] == list(DRAWN_COLOUR), frame
