# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per `AlphaOverCompositor` scenario: color sources into the compositor, then the probe.

Each scenario's layers are data, so the test builds its reference composite
from the same description the project was wired from.
"""

from dataclasses import dataclass
from typing import Any

from tatolab.compositor import AlphaOverCompositor
from tatolab.sdk import CompBuilder, graph_generator

import alpha_over_compositor_probes
from alpha_over_compositor_probes import (
    AlphaOverCompositeProbe,
    NeverPublishingVideoSource,
    ShallowestRingColorSource,
    SolidPremultipliedColorSource,
)


@dataclass(frozen=True)
class CompositedLayerUnderTest:
    """One layer: a solid color source, or `None` for one that never publishes, and its placement."""

    premultiplied_rgba: "tuple[int, int, int, int] | None"
    width: int = alpha_over_compositor_probes.CANVAS_WIDTH
    height: int = alpha_over_compositor_probes.CANVAS_HEIGHT
    x: int = 0
    y: int = 0
    opacity: float = 1.0


OPAQUE_GRAY = (90, 90, 90, 255)
OPAQUE_RED = (255, 0, 0, 255)
OPAQUE_BLUE = (0, 0, 255, 255)

LAYERS_BY_SCENARIO: "dict[str, list[CompositedLayerUnderTest]]" = {
    # A backmost layer smaller than the canvas, a half-transparent layer, a layer
    # at half opacity clipped at the bottom right, one clipped at the top left.
    "premultiplied_alpha": [
        CompositedLayerUnderTest((40, 80, 120, 255), width=24, height=16),
        CompositedLayerUnderTest((100, 0, 50, 128), width=12, height=8, x=4, y=4),
        CompositedLayerUnderTest((200, 200, 0, 255), width=10, height=10, x=26, y=18, opacity=0.5),
        CompositedLayerUnderTest((0, 160, 0, 160), width=6, height=6, x=-3, y=-3),
    ],
    "red_on_layer_1_blue_on_layer_2": [
        CompositedLayerUnderTest(OPAQUE_GRAY),
        CompositedLayerUnderTest(OPAQUE_RED, width=16, height=16, x=0, y=0),
        CompositedLayerUnderTest(OPAQUE_BLUE, width=16, height=16, x=8, y=4),
    ],
    "blue_on_layer_1_red_on_layer_2": [
        CompositedLayerUnderTest(OPAQUE_GRAY),
        CompositedLayerUnderTest(OPAQUE_BLUE, width=16, height=16, x=8, y=4),
        CompositedLayerUnderTest(OPAQUE_RED, width=16, height=16, x=0, y=0),
    ],
    "gray_under_red": [
        CompositedLayerUnderTest(OPAQUE_GRAY),
        CompositedLayerUnderTest(OPAQUE_RED, width=16, height=16, x=8, y=4),
    ],
    # Layer 1 would cover the whole canvas if it ever sent a frame.
    "layer_1_never_sends": [
        CompositedLayerUnderTest(OPAQUE_GRAY),
        CompositedLayerUnderTest(None),
        CompositedLayerUnderTest(OPAQUE_RED, width=8, height=8, x=2, y=2),
    ],
    "layer_0_never_sends": [
        CompositedLayerUnderTest(None),
        CompositedLayerUnderTest(OPAQUE_RED),
    ],
    # Past the eight layers one dispatch lays: the ninth and tenth are laid over the composite
    # of the first eight, each a 2x2 square of its own, the tenth half covering the ninth.
    "ten_layers": [
        CompositedLayerUnderTest(OPAQUE_GRAY),
        *(
            CompositedLayerUnderTest((20 * index, 0, 0, 255), width=2, height=2, x=2 * index, y=0)
            for index in range(1, 8)
        ),
        CompositedLayerUnderTest(OPAQUE_RED, width=4, height=4, x=4, y=6),
        CompositedLayerUnderTest(OPAQUE_BLUE, width=4, height=4, x=6, y=8, opacity=0.5),
    ],
    # Past the fifteen layers one frame program lays: the sixteenth is laid over the composite the
    # first program wrote, half covering the fifteenth.
    "sixteen_layers": [
        CompositedLayerUnderTest(OPAQUE_GRAY),
        *(
            CompositedLayerUnderTest((15 * index, 0, 0, 255), width=2, height=2, x=2 * index, y=0)
            for index in range(1, 14)
        ),
        CompositedLayerUnderTest(OPAQUE_RED, width=4, height=4, x=4, y=6),
        CompositedLayerUnderTest(OPAQUE_BLUE, width=4, height=4, x=6, y=8, opacity=0.5),
    ],
}


#: The layer added to a playing two-layer compositor, over gray and red.
BLUE_LAYER_WIRED_WHILE_PLAYING = LAYERS_BY_SCENARIO["red_on_layer_1_blue_on_layer_2"][2]

#: How often the probe of the project a layer joins while playing reports the newest composite.
REPORT_EVERY_SECONDS_WHILE_A_LAYER_JOINS = 0.5


def _wire_the_scenario(
    comp_builder: CompBuilder,
    scenario: str,
    *,
    layers: "list[CompositedLayerUnderTest] | None" = None,
    report_every_seconds: float = 0.0,
    color_source: Any = SolidPremultipliedColorSource,
    source_input_values_by_layer: "dict[int, dict[str, Any]] | None" = None,
) -> None:
    layers = LAYERS_BY_SCENARIO[scenario] if layers is None else layers
    compositor = comp_builder.add(
        AlphaOverCompositor,
        input_values={
            "width": alpha_over_compositor_probes.CANVAS_WIDTH,
            "height": alpha_over_compositor_probes.CANVAS_HEIGHT,
            **{
                f"layers.{layer_index}.{member}": value
                for layer_index, layer in enumerate(layers)
                for member, value in (("x", layer.x), ("y", layer.y), ("opacity", layer.opacity))
            },
        },
    )
    for layer_index, layer in enumerate(layers):
        if layer.premultiplied_rgba is None:
            source = comp_builder.add(NeverPublishingVideoSource)
        else:
            source = comp_builder.add(
                color_source,
                input_values={
                    "width": layer.width,
                    "height": layer.height,
                    "premultiplied_rgba": list(layer.premultiplied_rgba),
                    **(source_input_values_by_layer or {}).get(layer_index, {}),
                },
            )
        comp_builder.connect(source.output("video"), compositor.input(f"layers.{layer_index}.picture"))
    probe = comp_builder.add(
        AlphaOverCompositeProbe, input_values={"report_every_seconds": report_every_seconds}
    )
    comp_builder.connect(compositor.output("video"), probe.input("composite_from_upstream"))


@graph_generator
def premultiplied_layers_into_the_compositor(comp_builder: CompBuilder) -> None:
    _wire_the_scenario(comp_builder, "premultiplied_alpha")


@graph_generator
def red_on_layer_1_and_blue_on_layer_2_into_the_compositor(comp_builder: CompBuilder) -> None:
    _wire_the_scenario(comp_builder, "red_on_layer_1_blue_on_layer_2")


@graph_generator
def blue_on_layer_1_and_red_on_layer_2_into_the_compositor(comp_builder: CompBuilder) -> None:
    _wire_the_scenario(comp_builder, "blue_on_layer_1_red_on_layer_2")


@graph_generator
def a_layer_1_that_never_sends_into_the_compositor(comp_builder: CompBuilder) -> None:
    _wire_the_scenario(comp_builder, "layer_1_never_sends")


@graph_generator
def a_layer_0_that_never_sends_into_the_compositor(comp_builder: CompBuilder) -> None:
    _wire_the_scenario(comp_builder, "layer_0_never_sends")


@graph_generator
def ten_layers_into_the_compositor(comp_builder: CompBuilder) -> None:
    _wire_the_scenario(comp_builder, "ten_layers")


@graph_generator
def sixteen_layers_into_the_compositor(comp_builder: CompBuilder) -> None:
    _wire_the_scenario(comp_builder, "sixteen_layers")


@graph_generator
def gray_and_red_into_the_compositor_reporting_until_stopped(comp_builder: CompBuilder) -> None:
    """The first two layers of `red_on_layer_1_blue_on_layer_2`, its blue layer left to wire
    while the project plays, the probe reporting the newest composite over and over."""
    _wire_the_scenario(
        comp_builder,
        "red_on_layer_1_blue_on_layer_2",
        layers=LAYERS_BY_SCENARIO["red_on_layer_1_blue_on_layer_2"][:2],
        report_every_seconds=REPORT_EVERY_SECONDS_WHILE_A_LAYER_JOINS,
    )


@graph_generator
def sources_of_the_shallowest_ring_into_the_compositor(comp_builder: CompBuilder) -> None:
    """Gray under red, each through a ring of depth 1; red publishes eight frames for each gray
    one, so most of its frames arrive while the compositor holds an earlier one."""
    _wire_the_scenario(
        comp_builder,
        "gray_under_red",
        color_source=ShallowestRingColorSource,
        source_input_values_by_layer={0: {"publishes_once_in_runs": 8}},
    )


PROJECT_BY_SCENARIO = {
    "premultiplied_alpha": premultiplied_layers_into_the_compositor,
    "red_on_layer_1_blue_on_layer_2": red_on_layer_1_and_blue_on_layer_2_into_the_compositor,
    "blue_on_layer_1_red_on_layer_2": blue_on_layer_1_and_red_on_layer_2_into_the_compositor,
    "layer_1_never_sends": a_layer_1_that_never_sends_into_the_compositor,
    "layer_0_never_sends": a_layer_0_that_never_sends_into_the_compositor,
    "ten_layers": ten_layers_into_the_compositor,
    "sixteen_layers": sixteen_layers_into_the_compositor,
}
