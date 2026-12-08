# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Named-binding graphics draws, from Python.

Graphics dispatch is an always-present capability of `GpuContext`: there is no
installation step and no runtime-absent case, so the pass here — a fullscreen
triangle sampling an acquired texture into an acquired colour target — needs
nothing from the application but the node itself.

A kernel is an object: built in `setup()` from Slang text the engine compiles,
drawn per frame in `process()`, with bindings passed at draw by the shaders'
own names and never persisting on the kernel. What is worth breaking a build
over is that the draw runs, and that every way of getting the bindings wrong is
refused with a message naming what the shaders actually declare — the stage
claim before a kernel exists, the rest before any GPU work is submitted.

A node also draws indexed geometry out of vertex and index buffers it made,
and a draw that would read past either, or bind one in a role it was not made
for, is refused before submission. A depth-tested kernel draws against a depth
target the node acquired, and keeps the nearer of two overlapping quads whatever
order they are drawn in. A draw keeps the colour and depth an earlier draw left
in the targets it names in `keep`, and one pass writes two colour targets.

Every probe runs in its own node interpreter and reports one
`MARKER:PROBE_RESULT` JSON line; each test starts the probe's stream on
`tatolabd` and asserts on that line.
"""

from collections.abc import Callable

import pytest

import graphics_kernel_streams
from graphics_kernel_probes import (
    LEFT_HALF_RGBA,
    RIGHT_HALF_RGBA,
    SOURCE_BINDING,
    SURFACE_HEIGHT,
    SURFACE_WIDTH,
)
from runtime_process_under_test import RuntimeProcessUnderTest

PROBE_STREAMS = {
    "FullscreenTriangleDrawProbe": graphics_kernel_streams.fullscreen_triangle_draw_probe_alone,
    "GraphicsBindingRefusalProbe": graphics_kernel_streams.graphics_binding_refusal_probe_alone,
    "GraphicsStageMismatchProbe": graphics_kernel_streams.graphics_stage_mismatch_probe_alone,
    "GraphicsBufferBindingRefusalProbe": (
        graphics_kernel_streams.graphics_buffer_binding_refusal_probe_alone
    ),
    "GraphicsPassShapeRefusalProbe": (
        graphics_kernel_streams.graphics_pass_shape_refusal_probe_alone
    ),
    "RenderedFrameCpuReader": (
        graphics_kernel_streams.rendered_texture_frame_read_through_cpu_downstream
    ),
    "DepthTestedQuadsFrameReader": (
        graphics_kernel_streams.depth_tested_quads_frame_read_through_cpu_downstream
    ),
    "IndexedQuadsFrameReader": (
        graphics_kernel_streams.indexed_quads_frame_read_through_cpu_downstream
    ),
    "GeometryBufferRefusalProbe": graphics_kernel_streams.geometry_buffer_refusal_probe_alone,
    "RefilledIndexedQuadsFrameReader": (
        graphics_kernel_streams.refilled_indexed_quads_frame_read_through_cpu_downstream
    ),
    "KeptTargetsFrameReader": (
        graphics_kernel_streams.kept_targets_frame_read_through_cpu_downstream
    ),
    "TwoColourTargetsFrameReader": (
        graphics_kernel_streams.two_colour_targets_frame_read_through_cpu_downstream
    ),
}


def run_probe(
    start_tatolabd_running_stream: "Callable[..., RuntimeProcessUnderTest]", probe_class_name: str
) -> dict:
    """One probe, one observation dict — or a failure carrying the probe's own
    traceback, which names the cause better than a missing marker."""
    tatolabd = start_tatolabd_running_stream(PROBE_STREAMS[probe_class_name])
    observation = tatolabd.await_marker("PROBE_RESULT")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
    if "failure" in observation:
        pytest.fail(f"the probe raised in its node interpreter:\n{observation['failure']}")
    return observation


def spelled_the_same_way(message: str) -> str:
    """A message with the two spellings of a binding kind — the wire's
    `storage_image` and the engine type's `StorageImage` — made comparable."""
    return message.lower().replace("_", "")


@pytest.mark.requires_gpu
def test_a_python_node_draws_through_a_graphics_kernel(start_tatolabd_running_stream):
    """The demo: a pass rendered from a node interpreter, with named bindings and
    no application-supplied bridge."""
    observed = run_probe(start_tatolabd_running_stream, "FullscreenTriangleDrawProbe")

    assert observed["drew"] is True
    assert observed["surfaces_are_distinct"], (
        "the sampled input and the colour target must be different surfaces — "
        "a pass cannot sample a texture it is drawing into"
    )
    assert observed["binding_names"] == [SOURCE_BINDING], (
        "the kernel reports the shaders' own binding names, which is what a "
        "draw resolves against"
    )


@pytest.mark.requires_gpu
def test_a_rendered_texture_is_read_through_cpu_in_a_downstream_interpreter(
    start_tatolabd_running_stream,
):
    """A render target a Python node drew into crosses to another node
    interpreter, whose `cpu()` reads exactly the pixels the pass painted — on
    whatever flavour the device carries a render target across with."""
    assert_the_two_halves(run_probe(start_tatolabd_running_stream, "RenderedFrameCpuReader"))


def assert_the_two_halves(observed: dict) -> None:
    assert observed["shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]
    assert observed["every_left_pixel_is_the_left_colour"], (
        f"left half reads {observed['top_left_pixel']} at (0, 0), expected {LEFT_HALF_RGBA}"
    )
    assert observed["every_right_pixel_is_the_right_colour"], (
        f"right half reads {observed['bottom_right_pixel']} at the last pixel, "
        f"expected {RIGHT_HALF_RGBA}"
    )


@pytest.mark.requires_gpu
def test_a_python_node_draws_indexed_quads_out_of_its_own_geometry_buffers(
    start_tatolabd_running_stream,
):
    """Two quads, eight vertices of position and colour, twelve 16-bit indices:
    the halves read back exactly only if the indices, both attributes and the
    stride all reached the pipeline."""
    assert_the_two_halves(run_probe(start_tatolabd_running_stream, "IndexedQuadsFrameReader"))


@pytest.mark.requires_gpu
def test_a_python_node_fills_its_geometry_buffers_again_while_a_frame_runs(
    start_tatolabd_running_stream,
):
    """The same two quads, out of buffers made and written in a frame: the
    halves read back exactly only if each write landed where it said, the last
    over the first, and the indices cut across round trips came back whole."""
    assert_the_two_halves(
        run_probe(start_tatolabd_running_stream, "RefilledIndexedQuadsFrameReader")
    )


@pytest.mark.requires_gpu
def test_a_draw_reading_past_its_geometry_or_binding_it_in_the_wrong_role_is_refused(
    start_tatolabd_running_stream,
):
    observed = run_probe(start_tatolabd_running_stream, "GeometryBufferRefusalProbe")

    past = observed["index_past_the_vertices"]
    assert "names vertex 8" in past and "hold 8 vertex" in past, past
    assert "the index buffer holds 12" in observed["more_indices_than_the_buffer_holds"], (
        observed["more_indices_than_the_buffer_holds"]
    )
    wrong_role = observed["vertex_buffer_bound_as_index"]
    assert "index" in wrong_role and "vertex only" in wrong_role, wrong_role
    assert "reads vertices 0..9" in observed["more_vertices_than_the_buffer_holds"], (
        observed["more_vertices_than_the_buffer_holds"]
    )
    assert "stride of 16" in observed["attribute_past_the_stride"], (
        observed["attribute_past_the_stride"]
    )
    assert "usage" in observed["empty_usage"], observed["empty_usage"]
    assert observed["drew_after_the_refusals"] is True
    assert observed["vertex_buffer_usage"] == ["vertex"]
    assert observed["vertex_buffer_byte_size"] == 8 * 24


@pytest.mark.requires_gpu
def test_a_binding_declared_for_a_stage_that_does_not_read_it_is_refused_at_construction(
    start_tatolabd_running_stream,
):
    """The ticket's named validation case.

    A draw never revisits which stage reads what — the descriptor set layout is
    built once — so a wrong stage claim has to refuse where the multi-stage
    declaration is built. The traceback is asserted on, not just the message:
    "at construction" means the `create_graphics_kernel` line raised and no
    kernel object was ever handed back to draw with.
    """
    observed = run_probe(start_tatolabd_running_stream, "GraphicsStageMismatchProbe")

    stage_mismatch = observed["stage_mismatch"]
    assert SOURCE_BINDING in stage_mismatch, stage_mismatch
    assert "vertex" in stage_mismatch and "fragment" in stage_mismatch, (
        f"must name both the stage claimed and the stage the shaders read it in: "
        f"{stage_mismatch}"
    )

    raised_at = observed["stage_mismatch_traceback"]
    assert "create_graphics_kernel" in raised_at, (
        f"the refusal must come from the construction line: {raised_at}"
    )
    assert "kernel.draw(" not in raised_at, (
        f"a stage mismatch caught at the draw is caught too late: {raised_at}"
    )
    assert observed["the_corrected_declaration_drew"] is True, (
        "the same shaders with the stage claim corrected must still draw, or "
        "the refusal rejected the pass rather than the declaration"
    )


@pytest.mark.requires_gpu
def test_a_binding_the_shaders_do_not_declare_is_refused_at_construction(
    start_tatolabd_running_stream,
):
    """`bindings={name: (kind, stages)}` asserts against reflection: a name the
    shaders lack refuses before a kernel exists, naming what they have."""
    observed = run_probe(start_tatolabd_running_stream, "GraphicsBindingRefusalProbe")

    unknown = observed["unknown_at_construction"]
    assert "tint_amount" in unknown, f"must name the unknown binding: {unknown}"
    assert SOURCE_BINDING in unknown, (
        f"must name what the shaders do declare: {unknown}"
    )


@pytest.mark.requires_gpu
def test_a_binding_declared_as_the_wrong_kind_is_refused_at_construction(
    start_tatolabd_running_stream,
):
    observed = run_probe(start_tatolabd_running_stream, "GraphicsBindingRefusalProbe")

    mismatch = observed["kind_mismatch_at_construction"]
    assert SOURCE_BINDING in mismatch, mismatch
    assert "storageimage" in spelled_the_same_way(mismatch), (
        f"must name the kind claimed: {mismatch}"
    )
    assert "sampledtexture" in spelled_the_same_way(mismatch), (
        f"must name the kind the shaders declare: {mismatch}"
    )


@pytest.mark.requires_gpu
def test_leaving_one_of_the_shaders_bindings_undeclared_is_refused(
    start_tatolabd_running_stream,
):
    """A declaration is total: an unmentioned binding is how a draw silently
    binds nothing."""
    observed = run_probe(start_tatolabd_running_stream, "GraphicsBindingRefusalProbe")

    undeclared = observed["undeclared_at_construction"]
    assert "undeclared" in undeclared, undeclared
    assert "accounted for" in undeclared, undeclared


@pytest.mark.requires_gpu
def test_a_binding_the_shaders_do_not_declare_is_refused_at_the_draw(
    start_tatolabd_running_stream,
):
    observed = run_probe(start_tatolabd_running_stream, "GraphicsBindingRefusalProbe")

    unknown = observed["unknown_at_draw"]
    assert "tint_amount" in unknown, f"must name the unknown binding: {unknown}"
    assert SOURCE_BINDING in unknown, (
        f"must name what the shaders do declare: {unknown}"
    )


@pytest.mark.requires_gpu
def test_an_unsupplied_binding_is_refused_naming_the_shaders_bindings(
    start_tatolabd_running_stream,
):
    """No implicit default and no carried-over value: the kernel holds no
    binding state between draws to fall back on."""
    observed = run_probe(start_tatolabd_running_stream, "GraphicsBindingRefusalProbe")

    missing = observed["missing_at_draw"]
    assert SOURCE_BINDING in missing, f"must name the missing binding: {missing}"
    assert "not supplied" in missing, missing
    assert "do not persist between draws" in missing, (
        f"must say why there is no fallback: {missing}"
    )


@pytest.mark.requires_gpu
def test_a_binding_naming_an_unknown_surface_is_refused(start_tatolabd_running_stream):
    observed = run_probe(start_tatolabd_running_stream, "GraphicsBindingRefusalProbe")

    unresolvable = observed["unregistered_surface_at_draw"]
    assert "no-such-surface" in unresolvable, (
        f"must name the surface it could not resolve: {unresolvable}"
    )
    assert SOURCE_BINDING in unresolvable, (
        f"must name the binding that named it: {unresolvable}"
    )


@pytest.mark.requires_gpu
def test_a_refused_draw_leaves_the_kernel_drawable(start_tatolabd_running_stream):
    """Every refusal above raises before anything is submitted, so none of them
    strands the kernel holding half a draw's bindings."""
    observed = run_probe(start_tatolabd_running_stream, "GraphicsBindingRefusalProbe")
    assert observed["drew_after_the_refusals"] is True


@pytest.mark.requires_gpu
def test_a_uniform_buffer_binding_is_refused_naming_its_kind(
    start_tatolabd_running_stream,
):
    """No escalate op mints a uniform buffer, so a uniform-buffer binding is
    refused by name rather than pointed at whatever the descriptor last held."""
    observed = run_probe(start_tatolabd_running_stream, "GraphicsBufferBindingRefusalProbe")

    refusal = observed["buffer_kind_binding"]
    assert observed["buffer_binding"] in refusal, (
        f"must name the binding it cannot resolve: {refusal}"
    )
    assert "is uniform_buffer, which a draw cannot bind by surface id" in refusal, (
        refusal
    )


@pytest.mark.requires_gpu
def test_a_draw_naming_other_than_its_kernels_colour_targets_is_refused(
    start_tatolabd_running_stream,
):
    observed = run_probe(start_tatolabd_running_stream, "GraphicsPassShapeRefusalProbe")

    for observation_key, count in (("two_color_targets", 2), ("no_color_target", 0)):
        refusal = observed[observation_key]
        assert f"names {count} colour targets" in refusal, f"{observation_key}: {refusal}"
        assert "declares 1 colour attachments" in refusal, f"{observation_key}: {refusal}"

    five_formats = observed["five_attachment_formats"]
    assert "attachment_color_formats names 5 formats" in five_formats, five_formats
    assert "1 to 4 colour attachments" in five_formats, five_formats

    kept_elsewhere = observed["kept_surface_not_a_target"]
    assert "keep names" in kept_elsewhere, kept_elsewhere


@pytest.mark.requires_gpu
def test_a_python_node_keeps_its_colour_and_depth_targets_across_draws(
    start_tatolabd_running_stream,
):
    """The near left-half quad in one draw, then the far whole-frame quad in a
    second that keeps both targets: the halves read back exactly only if the
    second draw kept the first's colour and was tested against its depth."""
    assert_the_two_halves(run_probe(start_tatolabd_running_stream, "KeptTargetsFrameReader"))


@pytest.mark.requires_gpu
def test_a_python_node_writes_two_colour_targets_in_one_pass(start_tatolabd_running_stream):
    """The fragment stage's second output paints the halves into the second
    target, which is the frame read downstream."""
    assert_the_two_halves(run_probe(start_tatolabd_running_stream, "TwoColourTargetsFrameReader"))


@pytest.mark.requires_gpu
def test_a_python_node_draws_the_nearer_of_two_quads_against_its_depth_target(
    start_tatolabd_running_stream,
):
    """The near left-half quad is drawn before the far whole-frame one: the
    halves read back exactly only if the depth test kept the nearer quad, since
    without one the far quad paints the whole frame."""
    assert_the_two_halves(run_probe(start_tatolabd_running_stream, "DepthTestedQuadsFrameReader"))


@pytest.mark.requires_gpu
def test_a_depth_target_that_disagrees_with_its_kernel_or_format_is_refused(
    start_tatolabd_running_stream,
):
    """A depth target handed to a kernel with no depth test, a depth write with
    no test, and a colour texture asked for as a depth attachment each raise
    rather than draw something the caller did not ask for."""
    observed = run_probe(start_tatolabd_running_stream, "GraphicsPassShapeRefusalProbe")

    assert "declares no depth attachment" in observed["depth_target"], observed["depth_target"]
    assert "no depth_test" in observed["depth_write_alone"], observed["depth_write_alone"]
    refusal = observed["colour_texture_as_depth_attachment"]
    assert "cannot be a depth attachment" in refusal, refusal
