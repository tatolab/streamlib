# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a graphics kernel offers and refuses, read off the surface a node is handed.

The runtime's own classes are held to these Protocols member for member, so a
parameter that appears or vanishes on either one fails here or at the
conformance gate.
"""

import inspect

from tatolab.stream import GeometryBuffer, GpuContextFullAccess, GraphicsKernel


def test_a_draw_binds_vertex_and_index_buffers_but_no_depth_target():
    """Geometry reaches a draw through the buffers `create_geometry_buffer`
    makes; the offscreen pass attaches colour targets only, so no depth knob."""
    parameters = inspect.signature(GraphicsKernel.draw).parameters
    for name in ("vertex_buffers", "index_buffer", "index_type", "index_count",
                 "first_index", "vertex_offset", "vertex_count"):
        assert name in parameters, f"a draw takes `{name}`"
    assert parameters["vertex_count"].default is None, (
        "an indexed draw counts indices, so vertex_count is optional"
    )
    depth = [name for name in parameters if "depth" in name]
    assert depth == [], f"the pass attaches colour targets only: {depth}"


def test_a_graphics_kernel_declares_vertex_input_but_no_depth_or_multisample_state():
    """The pipeline the wire builds takes a vertex input, and is single-sampled
    and colour-only."""
    parameters = inspect.signature(GpuContextFullAccess.create_graphics_kernel).parameters
    assert parameters["vertex_input"].default is None
    unsupported = [name for name in parameters if "depth" in name or "multisample" in name]
    assert unsupported == [], (
        f"the graphics kernel builds single-sampled colour-only pipelines: {unsupported}"
    )


def test_a_geometry_buffer_is_made_from_bytes_for_named_roles():
    parameters = inspect.signature(GpuContextFullAccess.create_geometry_buffer).parameters
    assert list(parameters) == ["self", "data", "usage"]
    assert {"byte_size", "usage"} <= set(dir(GeometryBuffer))
