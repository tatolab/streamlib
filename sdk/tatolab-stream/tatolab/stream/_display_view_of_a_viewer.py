# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The node the runtime runs for a port viewer that asks for a display and view, linked from the
port it views and never drawn in the graph: each frame taken to the display through the view of
the project's OCIO config, drawn as Output transform draws it, or handed on unchanged where the
picture names no colour space or is already display colour.

A frame drawn through the view names the colour space the view writes; a frame handed on
unchanged names its own, none or a display colour space, which is how the viewer tells which
happened.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated

from tatolab.stream import (
    Input,
    InputPin,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    node,
)

from . import ocio_gpu
from .colour_config import DEFAULT_DISPLAY, DEFAULT_VIEW, FollowedColourConfig

__all__ = ["DisplayViewOfAViewer"]

DISPLAY_FORMAT = "rgba8_unorm"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
#: How many transforms it keeps built, one for each colour space it was handed lately.
MOST_TRANSFORMS_KEPT = 4


@node(execution="reactive")
def DisplayViewOfAViewer(
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    display: Input[str] = Input(DEFAULT_DISPLAY),
    view: Input[str] = Input(DEFAULT_VIEW),
    displayed: OutputPin[Texture],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Takes each frame of `picture` to `display` through `view` into `displayed`, or hands it on
    unchanged where it names no colour space or one of the config's display colour spaces."""
    followed = FollowedColourConfig(ctx.stream_project_directory)
    transforms = ocio_gpu.TransformsDrawnFromTheFrame(
        "A viewer's display view", DISPLAY_FORMAT, "viewer-display-view", MOST_TRANSFORMS_KEPT
    )
    output_ring = NodeOutputTextureRing(DISPLAY_FORMAT, _DRAWN_AND_SAMPLED_USAGE)

    def hand_on_unchanged(frame_ctx: RuntimeContextLimitedAccess, frame: Texture) -> None:
        transforms.report_why_nothing_is_handed_on(frame_ctx, None)
        displayed.write(frame, timestamp_ns=frame.timestamp_ns)

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = picture.read()
        if frame is None:
            return
        space = frame.colour.space
        if space is None:
            hand_on_unchanged(frame_ctx, frame)
            return
        try:
            followed_config = followed.opened()
        except ValueError as why:
            transforms.report_why_nothing_is_handed_on(frame_ctx, str(why))
            return
        if ocio_gpu.is_display_colour(followed_config[1], space):
            hand_on_unchanged(frame_ctx, frame)
            return
        transforms.draw_through_the_display_view(
            frame_ctx, frame, space, (display.get(), view.get()), followed_config, output_ring, displayed
        )

    return each_frame
