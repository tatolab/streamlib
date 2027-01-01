# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a graphics kernel offers and refuses, read off the surface a node is handed.

The runtime's own classes are held to these Protocols member for member, so a
parameter that appears or vanishes on either one fails here or at the
conformance gate.
"""

import inspect

from tatolab.sdk import (
    GeometryBuffer,
    GpuContextFullAccess,
    GpuContextLimitedAccess,
    GraphicsKernel,
)


def test_a_draw_binds_vertex_and_index_buffers_and_an_optional_depth_target():
    """Geometry reaches a draw through the buffers `create_geometry_buffer`
    makes; a depth target is named only by a depth-tested kernel's draw."""
    parameters = inspect.signature(GraphicsKernel.draw).parameters
    for name in ("vertex_buffers", "index_buffer", "index_type", "index_count",
                 "first_index", "vertex_offset", "index_ranges", "range_count",
                 "first_range", "vertex_count"):
        assert name in parameters, f"a draw takes `{name}`"
    assert parameters["vertex_count"].default is None, (
        "an indexed draw counts indices, so vertex_count is optional"
    )
    depth = [name for name in parameters if "depth" in name]
    assert depth == ["depth_target"], f"a draw's one depth knob is its target: {depth}"
    assert parameters["depth_target"].default is None


def test_a_draw_names_the_targets_it_keeps_and_clears_the_rest():
    """A draw clears every target unless `keep` names it, so a draw that says
    nothing paints the whole frame it publishes."""
    parameters = inspect.signature(GraphicsKernel.draw).parameters
    assert parameters["keep"].default is None
    names = list(parameters)
    assert names.index("keep") > max(names.index("color_targets"), names.index("depth_target")), (
        "keep comes after the targets it names"
    )


def test_a_mip_chain_is_acquired_filled_sampled_and_drawn_into_by_level():
    """A chained texture comes from `acquire_texture`, its levels below 0 from
    `fill_mip_chain`, its filtering from the kernel's `samplers`, and a draw
    into one level from `color_target_mip_levels`."""
    for access in (GpuContextFullAccess, GpuContextLimitedAccess):
        acquire = inspect.signature(access.acquire_texture).parameters
        assert acquire["mip_level_count"].default == 1, access
        assert list(inspect.signature(access.fill_mip_chain).parameters) == ["self", "texture"]
    compute = inspect.signature(GpuContextLimitedAccess.create_compute_kernel).parameters
    assert compute["samplers"].default is None
    kernel = inspect.signature(GpuContextFullAccess.create_graphics_kernel).parameters
    assert kernel["samplers"].default is None
    draw = inspect.signature(GraphicsKernel.draw).parameters
    assert draw["color_target_mip_levels"].default is None


def test_a_cube_is_acquired_and_drawn_into_by_face():
    """A cube comes from `acquire_texture`, and a draw into one face from
    `color_target_array_layers`."""
    for access in (GpuContextFullAccess, GpuContextLimitedAccess):
        acquire = inspect.signature(access.acquire_texture).parameters
        assert acquire["cube"].default is False, access
    draw = inspect.signature(GraphicsKernel.draw).parameters
    assert draw["color_target_array_layers"].default is None


def test_a_graphics_kernel_declares_vertex_input_and_depth_but_no_multisample_state():
    """The pipeline the wire builds takes a vertex input and an optional depth
    test, and is single-sampled."""
    parameters = inspect.signature(GpuContextFullAccess.create_graphics_kernel).parameters
    assert parameters["vertex_input"].default is None
    depth = [name for name in parameters if "depth" in name]
    assert depth == ["depth_test", "depth_write"], f"the depth knobs: {depth}"
    assert parameters["depth_test"].default is None
    assert parameters["depth_write"].default is None
    multisample = [name for name in parameters if "multisample" in name]
    assert multisample == [], (
        f"the graphics kernel builds single-sampled pipelines: {multisample}"
    )


def test_a_geometry_buffer_is_made_on_either_access_from_bytes_or_a_size_and_written_again():
    for access in (GpuContextFullAccess, GpuContextLimitedAccess):
        parameters = inspect.signature(access.create_geometry_buffer).parameters
        assert list(parameters) == ["self", "data", "usage", "byte_size"]
        assert parameters["byte_size"].default is None
    assert {"byte_size", "usage", "write"} <= set(dir(GeometryBuffer))
    assert list(inspect.signature(GeometryBuffer.write).parameters) == ["self", "data", "offset"]


def test_the_meshes_a_vertex_buffer_holds_are_named_for_a_recording_to_count():
    parameters = inspect.signature(GeometryBuffer.name_the_meshes).parameters
    assert list(parameters) == ["self", "first_vertices", "names"]


def test_a_draw_in_a_pass_list_takes_the_kernel_then_what_a_draw_takes_then_its_name():
    """A frame's draws are recorded into `pass_list()` with the arguments `kernel.draw()` takes,
    the kernel named first and the pass's name last."""
    from tatolab.sdk import PassList

    listed = list(inspect.signature(PassList.draw).parameters)
    alone = list(inspect.signature(GraphicsKernel.draw).parameters)
    assert listed == ["self", "kernel", *alone[1:], "name"], listed
    assert hasattr(GpuContextLimitedAccess, "pass_list")
    assert hasattr(PassList, "batch_number")
    assert hasattr(PassList, "gpu_times_of_completed_batches")
    assert hasattr(PassList, "cpu_ms_through_the_submit")
    assert hasattr(PassList, "gpu_wait_ms")
