# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for named-binding graphics draws, from where a kernel really runs.

A kernel is an object: built in a node's body where the capability is Full,
and drawn there or per frame. Every probe runs in a node interpreter of
its own and reports one `MARKER:PROBE_RESULT` JSON line.

What is worth breaking a build over is that a Python node can render a
pass — a fullscreen triangle sampling an acquired texture into an acquired
colour target, with no application-supplied bridge, and indexed geometry out of
vertex and index buffers it made — and that every way of getting the bindings
or the geometry wrong is refused by name: the stage ones before a kernel
exists, the rest before any GPU work is submitted.
"""

import json
import os
import traceback
from collections.abc import Sequence
from typing import Annotated, Callable

import numpy
from tatolab.stream import (
    ColorInfo,
    GpuContextFullAccess,
    InputPin,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

SURFACE_WIDTH = 64
SURFACE_HEIGHT = 64

COLOR_ATTACHMENT_FORMAT = "rgba8_unorm"

# A colour target must carry RENDER_ATTACHMENT; a sampled input must not have
# to, which is the whole difference between the two acquires.
SAMPLED_INPUT_TEXTURE_USAGE = [
    "texture_binding",
    "storage_binding",
    "copy_src",
    "copy_dst",
]
COLOR_TARGET_TEXTURE_USAGE = [
    "render_attachment",
    "texture_binding",
    "copy_src",
    "copy_dst",
]

RESULT_MARKER = "MARKER:PROBE_RESULT "

# The fragment stage's own name for the texture it samples. Nothing but the
# shader declares it, and a draw resolves against it.
SOURCE_BINDING = "source_image"

# The vertices are the shaders' own: the positions come out of the vertex
# index, so the pass needs no vertex buffer.
FULL_SCREEN_TRIANGLE_VERTEX_SLANG = """\
float4 main(uint vertex_index : SV_VulkanVertexID) : SV_Position {
    float2 corner = float2((vertex_index << 1) & 2, vertex_index & 2);
    return float4(corner * 2.0 - 1.0, 0.0, 1.0);
}
"""

INVERT_SAMPLED_INPUT_FRAGMENT_SLANG = """\
[[vk::binding(0, 0)]] Sampler2D source_image;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float4 source = source_image.Load(int3(int2(fragment_position.xy), 0));
    return float4(float3(1.0) - source.rgb, source.a);
}
"""

# A second binding no draw can name a surface for: no escalate op mints a
# uniform buffer, so nothing resolves one by surface id.
TINTED_SAMPLED_INPUT_FRAGMENT_SLANG = """\
[[vk::binding(0, 0)]] Sampler2D source_image;
struct TintBlock { float4 tint; };
[[vk::binding(1, 0)]] ConstantBuffer<TintBlock> tint_block;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float4 source = source_image.Load(int3(int2(fragment_position.xy), 0));
    return source * tint_block.tint;
}
"""

# The fragment stage is the only one that reads the texture, which is what a
# declaration naming the vertex stage contradicts. Spelled out because a dict's
# value type is invariant: the shape has to be the parameter's own, not the
# narrower one this literal would otherwise infer.
DECLARED_BINDINGS: dict[str, str | tuple[str, Sequence[str]]] = {
    SOURCE_BINDING: ("sampled_texture", ["fragment"])
}


def _report(probe_body) -> None:
    """One result line per probe, success or failure — the failure carries the
    traceback so the test fails on the cause rather than a missing marker."""
    try:
        observation = probe_body()
    except BaseException:  # noqa: BLE001 — re-raised by the asserting test
        observation = {"failure": traceback.format_exc()}
    log.info(RESULT_MARKER + json.dumps({"pid": os.getpid(), **observation}))


def _refusal_of(refused_call) -> str:
    """The message a wrong call raises, or a failure if it did not raise."""
    try:
        refused_call()
    except Exception as refusal:  # noqa: BLE001 — the refusal is the subject
        return str(refusal)
    raise AssertionError("the call was accepted; it should have been refused")


def _refusal_traceback_of(refused_call) -> str:
    """The traceback a wrong call raises, so a test can assert *which line*
    refused — construction or dispatch — rather than only what it said."""
    try:
        refused_call()
    except Exception:  # noqa: BLE001 — the refusal is the subject
        return traceback.format_exc()
    raise AssertionError("the call was accepted; it should have been refused")


def _invert_sampled_input_graphics_kernel(
    gpu: GpuContextFullAccess,
    bindings: dict[str, str | tuple[str, Sequence[str]]],
):
    """The conformance pass: a fullscreen triangle sampling one texture into
    one colour target."""
    return gpu.create_graphics_kernel(
        color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
        fragment_source=INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
        bindings=bindings,
        label="python-fullscreen-triangle",
    )


class _GraphicsKernelProbeBase:
    """Builds the conformance kernel and reports, from the node's body.

    Nothing upstream is needed: the probe acquires both surfaces itself, which
    is the point — a draw's colour target is an engine-owned texture the
    node names, not something handed to it.
    """

    # Declared, not merely assigned: `report_from` assigns it inside a nested
    # closure, which a type checker does not walk for attribute inference.
    _gpu_full_access: GpuContextFullAccess

    def report_from(self, ctx: RuntimeContextFullAccess) -> None:
        def observe() -> dict:
            gpu = ctx.gpu_full_access
            # Held for probes whose observation needs the capability itself
            # (a refusal at construction is observed by constructing).
            self._gpu_full_access = gpu
            kernel = _invert_sampled_input_graphics_kernel(gpu, DECLARED_BINDINGS)
            source = gpu.acquire_texture(
                SURFACE_WIDTH,
                SURFACE_HEIGHT,
                COLOR_ATTACHMENT_FORMAT,
                SAMPLED_INPUT_TEXTURE_USAGE,
            )
            color_target = gpu.acquire_texture(
                SURFACE_WIDTH,
                SURFACE_HEIGHT,
                COLOR_ATTACHMENT_FORMAT,
                COLOR_TARGET_TEXTURE_USAGE,
            )
            return self.observe(kernel, source, color_target)

        _report(observe)

    def draw_the_conformance_pass(self, kernel, source, color_target) -> None:
        """The one draw every probe here spells the same way."""
        kernel.draw(
            bindings={SOURCE_BINDING: source},
            color_targets=[color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=3,
        )

    def observe(self, kernel, source, color_target) -> dict:
        raise NotImplementedError


class _FullscreenTriangleDrawProbe(_GraphicsKernelProbeBase):
    def observe(self, kernel, source, color_target) -> dict:
        self.draw_the_conformance_pass(kernel, source, color_target)
        # Twice, over the same surfaces: the kernel keeps no binding state, so
        # a second draw that needed the first one's descriptors would fail
        # here rather than in whatever runs next.
        self.draw_the_conformance_pass(kernel, source, color_target)
        return {
            "drew": True,
            "binding_names": list(kernel.binding_names),
            "source_surface_id": source.surface_id,
            "color_target_surface_id": color_target.surface_id,
            "surfaces_are_distinct": source.surface_id != color_target.surface_id,
        }


@node.meta(description="Draws a fullscreen triangle sampling one texture into another")
@node(execution="manual")
def FullscreenTriangleDrawProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """The demo: a Python node renders a pass with named bindings.

    No bridge is installed anywhere, no vertex buffer exists, and the colour
    target is a texture this node acquired rather than one an application
    handed it.
    """
    _FullscreenTriangleDrawProbe().report_from(ctx)


class _GraphicsBindingRefusalProbe(_GraphicsKernelProbeBase):
    def observe(self, kernel, source, color_target) -> dict:
        gpu = self._gpu_full_access

        unknown_at_construction = _refusal_of(
            lambda: _invert_sampled_input_graphics_kernel(
                gpu, {"tint_amount": ("sampled_texture", ["fragment"])}
            )
        )
        kind_mismatch_at_construction = _refusal_of(
            lambda: _invert_sampled_input_graphics_kernel(
                gpu, {SOURCE_BINDING: ("storage_image", ["fragment"])}
            )
        )
        # A declaration is total: leaving one of the shaders' bindings out is
        # how a draw silently binds nothing.
        undeclared_at_construction = _refusal_of(
            lambda: gpu.create_graphics_kernel(
                color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
                vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
                fragment_source=TINTED_SAMPLED_INPUT_FRAGMENT_SLANG,
                bindings=DECLARED_BINDINGS,
            )
        )

        unknown_at_draw = _refusal_of(
            lambda: kernel.draw(
                bindings={SOURCE_BINDING: source, "tint_amount": source},
                color_targets=[color_target],
                extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
                vertex_count=3,
            )
        )
        missing_at_draw = _refusal_of(
            lambda: kernel.draw(
                bindings={},
                color_targets=[color_target],
                extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
                vertex_count=3,
            )
        )
        unregistered_surface_at_draw = _refusal_of(
            lambda: kernel.draw(
                bindings={SOURCE_BINDING: "no-such-surface"},
                color_targets=[color_target],
                extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
                vertex_count=3,
            )
        )

        # The kernel still draws: every refusal above raised before anything
        # was submitted, so none of them left it holding half a draw's state.
        self.draw_the_conformance_pass(kernel, source, color_target)
        return {
            "unknown_at_construction": unknown_at_construction,
            "kind_mismatch_at_construction": kind_mismatch_at_construction,
            "undeclared_at_construction": undeclared_at_construction,
            "unknown_at_draw": unknown_at_draw,
            "missing_at_draw": missing_at_draw,
            "unregistered_surface_at_draw": unregistered_surface_at_draw,
            "drew_after_the_refusals": True,
            "binding_names": list(kernel.binding_names),
        }


@node.meta(description="Every way of getting a draw's bindings wrong, refused by name")
@node(execution="manual")
def GraphicsBindingRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Unknown, missing, kind-mismatched and unresolvable, each raising with a
    message naming what the shaders actually declare."""
    _GraphicsBindingRefusalProbe().report_from(ctx)


class _GraphicsStageMismatchProbe(_GraphicsKernelProbeBase):
    def observe(self, kernel, source, color_target) -> dict:
        gpu = self._gpu_full_access

        def declare_the_texture_for_a_stage_that_does_not_read_it() -> None:
            gpu.create_graphics_kernel(
                color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
                vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
                fragment_source=INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
                bindings={SOURCE_BINDING: ("sampled_texture", ["vertex"])},
            )

        stage_mismatch = _refusal_of(
            declare_the_texture_for_a_stage_that_does_not_read_it
        )
        stage_mismatch_traceback = _refusal_traceback_of(
            declare_the_texture_for_a_stage_that_does_not_read_it
        )

        # The same shaders with the stage claim corrected build and draw, so
        # what the refusal rejected is the declaration and not the pass.
        self.draw_the_conformance_pass(kernel, source, color_target)
        return {
            "stage_mismatch": stage_mismatch,
            "stage_mismatch_traceback": stage_mismatch_traceback,
            "the_corrected_declaration_drew": True,
        }


@node.meta(description="A binding declared for a stage the shaders do not read it in")
@node(execution="manual")
def GraphicsStageMismatchProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """The ticket's named validation case, at the line it belongs to.

    A graphics kernel is always built from both stages, so the stage claim a
    declaration can get wrong is *which* of them reads the binding. A draw
    never revisits that, so the mistake has to refuse at construction — and the
    traceback proves it did, because there is no kernel object to draw with
    afterwards.
    """
    _GraphicsStageMismatchProbe().report_from(ctx)


class _GraphicsBufferBindingRefusalProbe(_GraphicsKernelProbeBase):
    def observe(self, kernel, source, color_target) -> dict:
        del kernel
        tinted = self._gpu_full_access.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=TINTED_SAMPLED_INPUT_FRAGMENT_SLANG,
            label="python-tinted-fullscreen-triangle",
        )
        binding_names = list(tinted.binding_names)
        buffer_binding = binding_names[1]
        buffer_kind_binding = _refusal_of(
            lambda: tinted.draw(
                bindings={SOURCE_BINDING: source, buffer_binding: source},
                color_targets=[color_target],
                extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
                vertex_count=3,
            )
        )
        return {
            "binding_names": binding_names,
            "buffer_binding": buffer_binding,
            "buffer_kind_binding": buffer_kind_binding,
        }


@node.meta(description="A uniform-buffer binding a draw cannot name a surface for")
@node(execution="manual")
def GraphicsBufferBindingRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """A uniform-buffer binding is reflected, declared and refused at the draw.

    No escalate op mints a uniform buffer, so a draw that accepted a surface
    here would bind whatever the descriptor last held. The name is read back
    off the kernel rather than spelled here — how reflection names a uniform
    block is the shader's business, and the refusal has to name whatever it
    named.
    """
    _GraphicsBufferBindingRefusalProbe().report_from(ctx)


class _GraphicsPassShapeRefusalProbe(_GraphicsKernelProbeBase):
    def observe(self, kernel, source, color_target) -> dict:
        gpu = self._gpu_full_access

        def draw_with(**unsupported) -> None:
            kernel.draw(
                bindings={SOURCE_BINDING: source},
                color_targets=[color_target],
                extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
                vertex_count=3,
                **unsupported,
            )

        second_color_target = gpu.acquire_texture(
            SURFACE_WIDTH,
            SURFACE_HEIGHT,
            COLOR_ATTACHMENT_FORMAT,
            COLOR_TARGET_TEXTURE_USAGE,
        )
        two_color_targets = _refusal_of(
            lambda: kernel.draw(
                bindings={SOURCE_BINDING: source},
                color_targets=[color_target, second_color_target],
                extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
                vertex_count=3,
                keep=[color_target],
            )
        )
        no_color_target = _refusal_of(
            lambda: kernel.draw(
                bindings={SOURCE_BINDING: source},
                color_targets=[],
                extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
                vertex_count=3,
            )
        )
        five_attachment_formats = _refusal_of(
            lambda: gpu.create_graphics_kernel(
                color_attachment_formats=[COLOR_ATTACHMENT_FORMAT] * 5,
                vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
                fragment_source=INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
                bindings=DECLARED_BINDINGS,
            )
        )
        depth_target = gpu.acquire_texture(
            SURFACE_WIDTH, SURFACE_HEIGHT, DEPTH_TARGET_FORMAT, DEPTH_TARGET_USAGE
        )
        return {
            "depth_target": _refusal_of(lambda: draw_with(depth_target=depth_target)),
            "depth_write_alone": _refusal_of(
                lambda: gpu.create_graphics_kernel(
                    color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
                    vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
                    fragment_source=INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
                    depth_write=True,
                )
            ),
            "colour_texture_as_depth_attachment": _refusal_of(
                lambda: gpu.acquire_texture(
                    SURFACE_WIDTH,
                    SURFACE_HEIGHT,
                    COLOR_ATTACHMENT_FORMAT,
                    DEPTH_TARGET_USAGE,
                )
            ),
            "two_color_targets": two_color_targets,
            "no_color_target": no_color_target,
            "five_attachment_formats": five_attachment_formats,
            "kept_surface_not_a_target": _refusal_of(lambda: draw_with(keep=[source])),
        }


@node.meta(description="Pass shapes a Python draw cannot ask for")
@node(execution="manual")
def GraphicsPassShapeRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """One colour target per colour format the kernel declares, one to four
    of those, a depth target only with a depth-tested kernel, and only a
    draw's own targets kept.

    Colour targets other than the kernel's count, a fifth colour format, a
    depth target handed to a kernel with no depth test, a depth write with no
    test, a colour texture asked for as a depth attachment, and a kept surface
    the draw does not render into are each refused rather than dropped, before
    anything is submitted.
    """
    _GraphicsPassShapeRefusalProbe().report_from(ctx)


# Two halves of exactly representable colours, so the frame read downstream
# either matches every pixel or names where it does not.
LEFT_HALF_RGBA = [255, 0, 0, 255]
RIGHT_HALF_RGBA = [0, 0, 255, 255]

TWO_HALVES_FRAGMENT_SLANG = f"""\
float4 main(float4 fragment_position : SV_Position) : SV_Target {{
    return fragment_position.x < {SURFACE_WIDTH // 2}.0
        ? float4(1.0, 0.0, 0.0, 1.0)
        : float4(0.0, 0.0, 1.0, 1.0);
}}
"""


def _send_the_rendered_frame_each_tick(
    video_to_downstream, color_target
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """What both producers do once they have drawn: resend the one frame, since
    a bag written before the reader's interpreter subscribed is lost."""

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        if color_target is None:
            return
        video_to_downstream.write(
            TextureToWrite.of_texture(color_target, ColorInfo()),
            timestamp_ns=ctx.time,
        )

    return each_frame


@node(execution="continuous", interval_ms=10)
def RenderedTextureFrameProducer(
    *,
    video_to_downstream: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Renders two known halves into a texture from its output pool, once,
    and sends that frame downstream on every tick — no link promises delivery,
    and a bag written before the reader's interpreter subscribed is lost."""

    _color_target = None

    try:
        gpu = ctx.gpu_full_access
        kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=TWO_HALVES_FRAGMENT_SLANG,
            label="python-two-halves",
        )
        _color_target = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, SURFACE_WIDTH, SURFACE_HEIGHT)
        kernel.draw(
            bindings={},
            color_targets=[_color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=3,
        )
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise

    return _send_the_rendered_frame_each_tick(video_to_downstream, _color_target)


# Two quads, each a flat colour carried per vertex: position (two floats) then
# colour (four floats), 24 bytes a vertex. The left quad is the left half's
# colour and the right quad the right half's, so the frame the reader checks
# is painted only if the indices, both attributes and the stride all landed.
INDEXED_QUADS_VERTEX_STRIDE = 24
INDEXED_QUADS_VERTEX_INPUT = [
    {
        "stride": INDEXED_QUADS_VERTEX_STRIDE,
        "attributes": [
            {"location": 0, "format": "rg32_float", "offset": 0},
            {"location": 1, "format": "rgba32_float", "offset": 8},
        ],
    }
]

POSITION_AND_COLOR_VERTEX_SLANG = """\
struct VertexInput {
    [[vk::location(0)]] float2 position : POSITION;
    [[vk::location(1)]] float4 color : COLOR;
};
struct VertexOutput {
    float4 position : SV_Position;
    float4 color : COLOR;
};
VertexOutput main(VertexInput input) {
    VertexOutput output;
    output.position = float4(input.position, 0.0, 1.0);
    output.color = input.color;
    return output;
}
"""

VERTEX_COLOR_FRAGMENT_SLANG = """\
float4 main(float4 fragment_position : SV_Position, float4 color : COLOR) : SV_Target {
    return color;
}
"""


def _indexed_quads_vertex_bytes() -> bytes:
    def quad(left: float, right: float, rgba: list[int]) -> list[list[float]]:
        color = [channel / 255.0 for channel in rgba]
        return [
            [left, -1.0, *color],
            [right, -1.0, *color],
            [right, 1.0, *color],
            [left, 1.0, *color],
        ]

    vertices = quad(-1.0, 0.0, LEFT_HALF_RGBA) + quad(0.0, 1.0, RIGHT_HALF_RGBA)
    return numpy.array(vertices, dtype=numpy.float32).tobytes()


# Two triangles a quad, the second quad's indices offset past the first's four
# corners.
INDEXED_QUADS_INDICES = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]
INDEXED_QUADS_VERTEX_COUNT = 8


def _indexed_quads_kernel(gpu: GpuContextFullAccess):
    return gpu.create_graphics_kernel(
        color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
        vertex_source=POSITION_AND_COLOR_VERTEX_SLANG,
        fragment_source=VERTEX_COLOR_FRAGMENT_SLANG,
        label="python-indexed-quads",
        vertex_input=INDEXED_QUADS_VERTEX_INPUT,
    )


@node(execution="continuous", interval_ms=10)
def IndexedQuadsFrameProducer(
    *,
    video_to_downstream: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws the two halves as indexed quads out of geometry buffers it made,
    once, and sends that frame downstream on every tick."""

    _color_target = None

    try:
        gpu = ctx.gpu_full_access
        kernel = _indexed_quads_kernel(gpu)
        vertices = gpu.create_geometry_buffer(_indexed_quads_vertex_bytes(), ["vertex"])
        indices = gpu.create_geometry_buffer(
            numpy.array(INDEXED_QUADS_INDICES, dtype=numpy.uint16).tobytes(), ["index"]
        )
        _color_target = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, SURFACE_WIDTH, SURFACE_HEIGHT)
        kernel.draw(
            bindings={},
            color_targets=[_color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_buffers=[vertices],
            index_buffer=indices,
            index_type="uint16",
        )
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise

    return _send_the_rendered_frame_each_tick(video_to_downstream, _color_target)


# Indices laid this far into their buffer straddle the first mebibyte, the most
# one refill round trip carries, so they land only if the write is cut and laid
# back together in order.
INDICES_STRADDLING_THE_FIRST_MEBIBYTE_FROM = (1 << 20) // 2 - 3


@node(execution="continuous", interval_ms=10)
def RefilledIndexedQuadsFrameProducer(
    *,
    video_to_downstream: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws the two halves as indexed quads out of geometry buffers it makes
    and fills while its first frame runs: the vertices written wrong first, then
    right in two halves, and the indices past the first mebibyte of theirs."""

    try:
        kernel = _indexed_quads_kernel(ctx.gpu_full_access)
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise
    color_target = None

    def draw_once(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal color_target
        gpu = frame_ctx.gpu_limited_access
        vertex_bytes = _indexed_quads_vertex_bytes()
        vertices = gpu.create_geometry_buffer(None, ["vertex"], byte_size=len(vertex_bytes))
        vertices.write(b"\xff" * len(vertex_bytes))
        half = len(vertex_bytes) // 2
        vertices.write(vertex_bytes[half:], offset=half)
        vertices.write(vertex_bytes[:half])
        index_bytes = (
            bytes(2 * INDICES_STRADDLING_THE_FIRST_MEBIBYTE_FROM)
            + numpy.array(INDEXED_QUADS_INDICES, dtype=numpy.uint16).tobytes()
        )
        indices = gpu.create_geometry_buffer(index_bytes, ["index"])
        color_target = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, SURFACE_WIDTH, SURFACE_HEIGHT)
        kernel.draw(
            bindings={},
            color_targets=[color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_buffers=[vertices],
            index_buffer=indices,
            index_type="uint16",
            index_count=len(INDEXED_QUADS_INDICES),
            first_index=INDICES_STRADDLING_THE_FIRST_MEBIBYTE_FROM,
        )

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        if color_target is None:
            try:
                draw_once(frame_ctx)
            except BaseException:
                _report(lambda: {"failure": "the producer's frame: " + traceback.format_exc()})
                raise
        _send_the_rendered_frame_each_tick(video_to_downstream, color_target)(frame_ctx)

    return each_frame


# A depth target is one pass's own attachment, acquired by the node that draws.
DEPTH_TARGET_FORMAT = "depth32_float"
DEPTH_TARGET_USAGE = ["depth_attachment"]

# Two quads from one instanced draw of six fabricated vertices each, drawn in
# this order: the left half's colour over the left half, near, then the right
# half's colour over the whole frame, far. Only a depth test keeps the left
# half; without one the far quad, drawn last, paints the whole frame.
NEAR_LEFT_HALF_THEN_FAR_WHOLE_FRAME_VERTEX_SLANG = """\
static const float2 QUAD_CORNERS[6] = {
    float2(0.0, 0.0), float2(1.0, 0.0), float2(1.0, 1.0),
    float2(0.0, 0.0), float2(1.0, 1.0), float2(0.0, 1.0),
};
struct Shaded {
    float4 position : SV_Position;
    float4 color : COLOR;
};
Shaded main(uint vertex_index : SV_VulkanVertexID, uint instance_index : SV_VulkanInstanceID) {
    float2 corner = QUAD_CORNERS[vertex_index];
    bool near_left_half = instance_index == 0;
    float right_edge = near_left_half ? 0.0 : 1.0;
    Shaded shaded;
    shaded.position = float4(
        lerp(-1.0, right_edge, corner.x), corner.y * 2.0 - 1.0,
        near_left_half ? 0.25 : 0.75, 1.0);
    shaded.color = near_left_half ? float4(1.0, 0.0, 0.0, 1.0) : float4(0.0, 0.0, 1.0, 1.0);
    return shaded;
}
"""


@node(execution="continuous", interval_ms=10)
def DepthTestedQuadsFrameProducer(
    *,
    video_to_downstream: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws the near left-half quad before the far whole-frame one against a
    depth target it acquired, once, and sends that frame downstream on every
    tick: the two halves read back only if the depth test kept the nearer
    quad."""

    _color_target = None

    try:
        gpu = ctx.gpu_full_access
        kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=NEAR_LEFT_HALF_THEN_FAR_WHOLE_FRAME_VERTEX_SLANG,
            fragment_source=VERTEX_COLOR_FRAGMENT_SLANG,
            label="python-depth-tested-quads",
            depth_test="less",
        )
        depth_target = gpu.acquire_texture(
            SURFACE_WIDTH, SURFACE_HEIGHT, DEPTH_TARGET_FORMAT, DEPTH_TARGET_USAGE
        )
        _color_target = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, SURFACE_WIDTH, SURFACE_HEIGHT)
        kernel.draw(
            bindings={},
            color_targets=[_color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=6,
            instance_count=2,
            depth_target=depth_target,
        )
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise

    return _send_the_rendered_frame_each_tick(video_to_downstream, _color_target)


@node.meta(description="Every way of getting a draw's geometry wrong, refused by name")
@node(execution="manual")
def GeometryBufferRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """An index past the vertices, more indices than the buffer holds, a buffer
    bound in a role it was not made for, and a vertex input that disagrees with
    itself — each raising before anything is submitted."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        kernel = _indexed_quads_kernel(gpu)
        vertices = gpu.create_geometry_buffer(_indexed_quads_vertex_bytes(), ["vertex"])
        past_the_vertices = gpu.create_geometry_buffer(
            numpy.array([0, 1, INDEXED_QUADS_VERTEX_COUNT], dtype=numpy.uint32).tobytes(),
            ["index"],
        )
        indices = gpu.create_geometry_buffer(
            numpy.array(INDEXED_QUADS_INDICES, dtype=numpy.uint16).tobytes(), ["index"]
        )
        color_target = gpu.acquire_texture(
            SURFACE_WIDTH, SURFACE_HEIGHT, COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE
        )

        def draw_with(**geometry) -> None:
            kernel.draw(
                bindings={},
                color_targets=[color_target],
                extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
                **geometry,
            )

        observation = {
            "index_past_the_vertices": _refusal_of(
                lambda: draw_with(vertex_buffers=[vertices], index_buffer=past_the_vertices)
            ),
            "more_indices_than_the_buffer_holds": _refusal_of(
                lambda: draw_with(
                    vertex_buffers=[vertices],
                    index_buffer=indices,
                    index_type="uint16",
                    index_count=len(INDEXED_QUADS_INDICES) + 3,
                )
            ),
            "vertex_buffer_bound_as_index": _refusal_of(
                lambda: draw_with(vertex_buffers=[vertices], index_buffer=vertices)
            ),
            "more_vertices_than_the_buffer_holds": _refusal_of(
                lambda: draw_with(
                    vertex_buffers=[vertices], vertex_count=INDEXED_QUADS_VERTEX_COUNT + 1
                )
            ),
            "attribute_past_the_stride": _refusal_of(
                lambda: gpu.create_graphics_kernel(
                    color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
                    vertex_source=POSITION_AND_COLOR_VERTEX_SLANG,
                    fragment_source=VERTEX_COLOR_FRAGMENT_SLANG,
                    vertex_input=[
                        {
                            "stride": 16,
                            "attributes": [
                                {"location": 0, "format": "rg32_float", "offset": 0},
                                {"location": 1, "format": "rgba32_float", "offset": 8},
                            ],
                        }
                    ],
                )
            ),
            "empty_usage": _refusal_of(lambda: gpu.create_geometry_buffer(b"\0" * 4, [])),
        }
        # Still drawable: none of the refusals left the kernel half-bound.
        draw_with(vertex_buffers=[vertices], index_buffer=indices, index_type="uint16")
        observation["drew_after_the_refusals"] = True
        observation["vertex_buffer_usage"] = vertices.usage
        observation["vertex_buffer_byte_size"] = vertices.byte_size
        return observation

    _report(observe)


@node.meta(description="Reads a rendered frame's pixels through cpu() in its own interpreter")
@node(execution="reactive")
def RenderedFrameCpuReader(
    *,
    video_from_upstream: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads the first frame it is handed through `cpu()`, in a node
    interpreter of its own, and reports what each half holds."""

    reported = False

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        if reported:
            return
        frame = video_from_upstream.read()
        if frame is None:
            return
        reported = True

        def observe() -> dict:
            with frame.cpu() as host_pixels:
                pixels = numpy.array(host_pixels, copy=True)
            left_half = pixels[:, : SURFACE_WIDTH // 2]
            right_half = pixels[:, SURFACE_WIDTH // 2 :]
            return {
                "shape": list(pixels.shape),
                "every_left_pixel_is_the_left_colour": bool(
                    (left_half == LEFT_HALF_RGBA).all()
                ),
                "every_right_pixel_is_the_right_colour": bool(
                    (right_half == RIGHT_HALF_RGBA).all()
                ),
                "top_left_pixel": pixels[0, 0].tolist(),
                "bottom_right_pixel": pixels[-1, -1].tolist(),
            }

        _report(observe)

    return each_frame


@node(execution="continuous", interval_ms=10)
def KeptTargetsFrameProducer(
    *,
    video_to_downstream: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws the near left-half quad, then in a second draw that keeps its
    colour and depth targets the far whole-frame quad, once, and sends that
    frame downstream on every tick: the two halves read back only if the second
    draw kept both, since a cleared colour target loses the left half and a
    cleared depth target lets the far quad paint over it."""

    _color_target = None

    try:
        gpu = ctx.gpu_full_access
        kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=NEAR_LEFT_HALF_THEN_FAR_WHOLE_FRAME_VERTEX_SLANG,
            fragment_source=VERTEX_COLOR_FRAGMENT_SLANG,
            label="python-kept-targets",
            depth_test="less",
        )
        depth_target = gpu.acquire_texture(
            SURFACE_WIDTH, SURFACE_HEIGHT, DEPTH_TARGET_FORMAT, DEPTH_TARGET_USAGE
        )
        _color_target = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, SURFACE_WIDTH, SURFACE_HEIGHT)
        kernel.draw(
            bindings={},
            color_targets=[_color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=6,
            first_instance=0,
            depth_target=depth_target,
        )
        kernel.draw(
            bindings={},
            color_targets=[_color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=6,
            first_instance=1,
            depth_target=depth_target,
            keep=[_color_target, depth_target],
        )
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise

    return _send_the_rendered_frame_each_tick(video_to_downstream, _color_target)


# The first output paints its whole target one colour; the second paints the
# two halves, so the frame read downstream from the second target shows them
# only if the second output landed in the second target.
FIRST_OUTPUT_SOLID_SECOND_OUTPUT_TWO_HALVES_FRAGMENT_SLANG = f"""\
struct Outputs {{
    float4 solid : SV_Target0;
    float4 halves : SV_Target1;
}};
Outputs main(float4 fragment_position : SV_Position) {{
    Outputs outputs;
    outputs.solid = float4(0.0, 1.0, 0.0, 1.0);
    outputs.halves = fragment_position.x < {SURFACE_WIDTH // 2}.0
        ? float4(1.0, 0.0, 0.0, 1.0)
        : float4(0.0, 0.0, 1.0, 1.0);
    return outputs;
}}
"""


@node(execution="continuous", interval_ms=10)
def TwoColourTargetsFrameProducer(
    *,
    video_to_downstream: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws one pass into two colour targets, once, and sends the second
    downstream on every tick: it holds the two halves only if the fragment
    stage's second output landed in it."""

    _second_target = None

    try:
        gpu = ctx.gpu_full_access
        kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT, COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=FIRST_OUTPUT_SOLID_SECOND_OUTPUT_TWO_HALVES_FRAGMENT_SLANG,
            label="python-two-colour-targets",
        )
        first_target = gpu.acquire_texture(
            SURFACE_WIDTH,
            SURFACE_HEIGHT,
            COLOR_ATTACHMENT_FORMAT,
            COLOR_TARGET_TEXTURE_USAGE,
        )
        _second_target = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, SURFACE_WIDTH, SURFACE_HEIGHT)
        kernel.draw(
            bindings={},
            color_targets=[first_target, _second_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=3,
        )
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise

    return _send_the_rendered_frame_each_tick(video_to_downstream, _second_target)
