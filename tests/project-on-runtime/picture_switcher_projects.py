# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Color sources of different sizes into a `PictureSwitcher`, then the compositor suite's probe."""

from tatolab.compositor import PictureSwitcher
from tatolab.sdk import CompBuilder, graph_generator

from alpha_over_compositor_probes import (
    CANVAS_HEIGHT,
    CANVAS_WIDTH,
    AlphaOverCompositeProbe,
    SolidPremultipliedColorSource,
)

OPAQUE_RED = (255, 0, 0, 255)
OPAQUE_BLUE = (0, 0, 255, 255)

REPORT_EVERY_SECONDS = 0.5


@graph_generator
def a_wide_red_and_a_tall_blue_picture_into_the_switcher(comp_builder: CompBuilder) -> None:
    """Red is live and twice as wide as the canvas's shape; blue is half as wide as it is tall."""
    switcher = comp_builder.add(
        PictureSwitcher,
        input_values={"width": CANVAS_WIDTH, "height": CANVAS_HEIGHT, "fit": "fit"},
    )
    for index, (color, width, height) in enumerate(
        [(OPAQUE_RED, 2 * CANVAS_WIDTH, CANVAS_HEIGHT), (OPAQUE_BLUE, CANVAS_HEIGHT // 2, CANVAS_HEIGHT)]
    ):
        source = comp_builder.add(
            SolidPremultipliedColorSource,
            input_values={"width": width, "height": height, "premultiplied_rgba": list(color)},
        )
        comp_builder.connect(source.output("video"), switcher.input(f"pictures.{index}.picture"))
    probe = comp_builder.add(
        AlphaOverCompositeProbe, input_values={"report_every_seconds": REPORT_EVERY_SECONDS}
    )
    comp_builder.connect(switcher.output("video"), probe.input("composite_from_upstream"))
