# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per shader-node scenario: a Python source into shader nodes into a Python sink."""

from tatolab.sdk import CompBuilder, graph_generator

from float_picture_cpu_read_probes import (
    FloatPictureCpuReadingSink,
    FloatPictureDrawingSource,
)
from shader_node_probes import (
    FrameDiscardingSink,
    HalfRedQuarterGreen,
    KnownPixelsVideoSource,
    QuarterAmount,
    ShadedFramePixelReadingSink,
)
from shader_node_shaders import (
    horizontal_blur,
    invert,
    red_ramp_of_the_extent_of,
    swap_red_and_blue,
    tint,
    tint_by_a_color_and_lift,
)


def _source_into_tint_into_sink(
    comp_builder: CompBuilder, texture_format: str
) -> None:
    source = comp_builder.add(
        KnownPixelsVideoSource, input_values={"texture_format": texture_format}
    )
    shaded = comp_builder.add(tint)
    sink = comp_builder.add(ShadedFramePixelReadingSink)
    comp_builder.connect(source.output("video"), shaded.input("image"))
    comp_builder.connect(shaded.output("result"), sink.input("shaded"))


@graph_generator
def rgba_source_into_tint_into_sink(comp_builder: CompBuilder) -> None:
    _source_into_tint_into_sink(comp_builder, "rgba8_unorm")


@graph_generator
def bgra_source_into_tint_into_sink(comp_builder: CompBuilder) -> None:
    _source_into_tint_into_sink(comp_builder, "bgra8_unorm")


@graph_generator
def r8_source_into_tint_into_sink(comp_builder: CompBuilder) -> None:
    _source_into_tint_into_sink(comp_builder, "r8_unorm")


@graph_generator
def r16_float_source_into_tint_into_sink(comp_builder: CompBuilder) -> None:
    _source_into_tint_into_sink(comp_builder, "r16_float")


@graph_generator
def r32_float_source_into_tint_into_sink(comp_builder: CompBuilder) -> None:
    _source_into_tint_into_sink(comp_builder, "r32_float")


@graph_generator
def rg16_float_source_into_tint_into_sink(comp_builder: CompBuilder) -> None:
    _source_into_tint_into_sink(comp_builder, "rg16_float")


@graph_generator
def float_picture_into_tint_into_blur_into_sink(comp_builder: CompBuilder) -> None:
    source = comp_builder.add(FloatPictureDrawingSource)
    tinted = comp_builder.add(tint)
    blurred = comp_builder.add(horizontal_blur)
    sink = comp_builder.add(FloatPictureCpuReadingSink)
    comp_builder.connect(source.output("picture"), tinted.input("image"))
    comp_builder.connect(tinted.output("result"), blurred.input("image"))
    comp_builder.connect(blurred.output("result"), sink.input("picture"))


def _source_into_shader_chain_into_sink(
    comp_builder: CompBuilder, shader_nodes, *, every_intermediate_read_twice: bool
) -> None:
    source = comp_builder.add(
        KnownPixelsVideoSource, input_values={"texture_format": "rgba8_unorm"}
    )
    upstream = source.output("video")
    for position, shader_node in enumerate(shader_nodes):
        shaded = comp_builder.add(shader_node, name=shader_node.__name__)
        comp_builder.connect(upstream, shaded.input("image"))
        upstream = shaded.output("result")
        if every_intermediate_read_twice and position < len(shader_nodes) - 1:
            second_reader = comp_builder.add(
                FrameDiscardingSink, name=f"second_reader_of_{shader_node.__name__}"
            )
            comp_builder.connect(upstream, second_reader.input("discarded"))
    sink = comp_builder.add(ShadedFramePixelReadingSink)
    comp_builder.connect(upstream, sink.input("shaded"))


POINT_WISE_CHAIN = (tint, invert, swap_red_and_blue)
CHAIN_WITH_A_BLUR_IN_THE_MIDDLE = (tint, horizontal_blur, invert)


@graph_generator
def point_wise_chain_fused(comp_builder: CompBuilder) -> None:
    _source_into_shader_chain_into_sink(
        comp_builder, POINT_WISE_CHAIN, every_intermediate_read_twice=False
    )


@graph_generator
def point_wise_chain_unfused_by_a_second_reader_of_each_intermediate(
    comp_builder: CompBuilder,
) -> None:
    _source_into_shader_chain_into_sink(
        comp_builder, POINT_WISE_CHAIN, every_intermediate_read_twice=True
    )


@graph_generator
def tint_into_invert_fused_publishing_until_stopped(
    comp_builder: CompBuilder,
) -> None:
    source = comp_builder.add(
        KnownPixelsVideoSource,
        name="source",
        input_values={
            "texture_format": "rgba8_unorm",
        },
    )
    tinted = comp_builder.add(tint, name="tint")
    inverted = comp_builder.add(invert, name="invert")
    sink = comp_builder.add(ShadedFramePixelReadingSink, name="sink")
    comp_builder.connect(source.output("video"), tinted.input("image"))
    comp_builder.connect(tinted.output("result"), inverted.input("image"))
    comp_builder.connect(inverted.output("result"), sink.input("shaded"))


@graph_generator
def tint_into_swap_into_invert_fused_publishing_until_stopped(
    comp_builder: CompBuilder,
) -> None:
    source = comp_builder.add(
        KnownPixelsVideoSource,
        name="source",
        input_values={
            "texture_format": "rgba8_unorm",
        },
    )
    tinted = comp_builder.add(tint, name="tint")
    swapped = comp_builder.add(swap_red_and_blue, name="swap_red_and_blue")
    inverted = comp_builder.add(invert, name="invert")
    sink = comp_builder.add(ShadedFramePixelReadingSink, name="sink")
    comp_builder.connect(source.output("video"), tinted.input("image"))
    comp_builder.connect(tinted.output("result"), swapped.input("image"))
    comp_builder.connect(swapped.output("result"), inverted.input("image"))
    comp_builder.connect(inverted.output("result"), sink.input("shaded"))


@graph_generator
def tint_and_invert_each_an_island_of_its_own_publishing_until_stopped(
    comp_builder: CompBuilder,
) -> None:
    source = comp_builder.add(
        KnownPixelsVideoSource,
        name="source",
        input_values={
            "texture_format": "rgba8_unorm",
        },
    )
    tinted = comp_builder.add(tint, name="tint")
    discard = comp_builder.add(FrameDiscardingSink, name="discard")
    inverted = comp_builder.add(invert, name="invert")
    sink = comp_builder.add(ShadedFramePixelReadingSink, name="sink")
    comp_builder.connect(source.output("video"), tinted.input("image"))
    comp_builder.connect(tinted.output("result"), discard.input("discarded"))
    comp_builder.connect(source.output("video"), inverted.input("image"))
    comp_builder.connect(inverted.output("result"), sink.input("shaded"))


@graph_generator
def chain_with_a_blur_in_the_middle(comp_builder: CompBuilder) -> None:
    _source_into_shader_chain_into_sink(
        comp_builder,
        CHAIN_WITH_A_BLUR_IN_THE_MIDDLE,
        every_intermediate_read_twice=False,
    )


def _function_node_into_the_amount_of_tint(
    comp_builder: CompBuilder, *, tint_fused_into_invert: bool
) -> None:
    source = comp_builder.add(
        KnownPixelsVideoSource,
        input_values={
            "texture_format": "rgba8_unorm",
        },
    )
    quarter_amount = comp_builder.add(QuarterAmount)
    tinted = comp_builder.add(tint, name="tint")
    sink = comp_builder.add(ShadedFramePixelReadingSink)
    comp_builder.connect(source.output("video"), tinted.input("image"))
    comp_builder.connect(quarter_amount.output("result"), tinted.input("amount"))
    shaded = tinted.output("result")
    if tint_fused_into_invert:
        inverted = comp_builder.add(invert, name="invert")
        comp_builder.connect(shaded, inverted.input("image"))
        shaded = inverted.output("result")
    comp_builder.connect(shaded, sink.input("shaded"))


@graph_generator
def function_node_into_the_amount_of_a_tint(comp_builder: CompBuilder) -> None:
    _function_node_into_the_amount_of_tint(comp_builder, tint_fused_into_invert=False)


@graph_generator
def function_node_into_the_amount_of_a_tint_fused_into_invert(
    comp_builder: CompBuilder,
) -> None:
    _function_node_into_the_amount_of_tint(comp_builder, tint_fused_into_invert=True)


@graph_generator
def source_into_a_shader_reading_only_the_extent_of_its_image(
    comp_builder: CompBuilder,
) -> None:
    source = comp_builder.add(
        KnownPixelsVideoSource, input_values={"texture_format": "rgba8_unorm"}
    )
    ramp = comp_builder.add(red_ramp_of_the_extent_of)
    sink = comp_builder.add(ShadedFramePixelReadingSink)
    comp_builder.connect(source.output("video"), ramp.input("extent_from"))
    comp_builder.connect(ramp.output("result"), sink.input("shaded"))


def _source_into_a_color_tint_into_sink(
    comp_builder: CompBuilder, *, color_linked_from_a_function_node: bool
) -> None:
    source = comp_builder.add(
        KnownPixelsVideoSource,
        input_values={
            "texture_format": "rgba8_unorm",
        },
    )
    tinted = comp_builder.add(tint_by_a_color_and_lift, name="tint")
    sink = comp_builder.add(ShadedFramePixelReadingSink)
    comp_builder.connect(source.output("video"), tinted.input("image"))
    if color_linked_from_a_function_node:
        color = comp_builder.add(HalfRedQuarterGreen, name="color")
        comp_builder.connect(color.output("result"), tinted.input("tint_color"))
    comp_builder.connect(tinted.output("result"), sink.input("shaded"))


@graph_generator
def source_into_a_color_tint_into_sink(comp_builder: CompBuilder) -> None:
    _source_into_a_color_tint_into_sink(
        comp_builder, color_linked_from_a_function_node=False
    )


@graph_generator
def function_node_into_the_color_of_a_tint(comp_builder: CompBuilder) -> None:
    _source_into_a_color_tint_into_sink(
        comp_builder, color_linked_from_a_function_node=True
    )
