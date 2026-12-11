# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`OutputTransform`: a scene-linear picture taken to a display through a view of an OCIO
config, the step from light to display colour, with the shader OpenColorIO writes for it.

The picture names the colour space it is in, and OCIO converts from there, so a picture in
Linear Rec.709 and one in ACEScg each reach the display right. The transform depends on that
name, which arrives with the frame, so its kernel is asked for from the frame and built off it:
until it is ready, nothing is handed on.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated

from tatolab.stream import (
    Description,
    Input,
    InputPin,
    Label,
    NodeOutputTextureRing,
    OutputPin,
    PinControl,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    node,
)

from tatolab.stream.colour_config import DEFAULT_DISPLAY, DEFAULT_VIEW, FollowedColourConfig

from tatolab.stream import ocio_gpu
from tatolab.stream.ocio_gpu import display_colour, display_view_transform

__all__ = ["DEFAULT_DISPLAY", "DEFAULT_VIEW", "OutputTransform", "display_colour", "display_view_transform"]

#: The colour space a picture that names none is read as: Scene Render's working space.
UNNAMED_PICTURE_SPACE = "Linear Rec.709 (sRGB)"

PICTURE_FORMAT = "rgba16_float"
DISPLAY_FORMAT = "rgba8_unorm"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
#: How many transforms it keeps built, one for each colour space, display and view it was asked
#: for lately, so switching back and forth builds nothing again.
MOST_TRANSFORMS_KEPT = 4


@node.meta(
    category="Color",
    description=(
        "Take a scene-linear picture to a display: the light a renderer or a camera's footage "
        "holds, through a view of the project's OCIO config, into an 8-bit picture for a "
        "screen. OpenColorIO writes the shader. Link Scene Render's `scene_linear` to "
        "`picture`.\n\n"
        "The picture names the colour space it is in, and the transform converts from there; "
        "one that names none is read as Linear Rec.709. A picture in a camera's log space "
        "decoded from video levels is first taken back to the code values the camera recorded. `display` and `view` pick the screen and "
        "the look of the step to it, by their names in the config: `sRGB - Display` and "
        "`ACES 2.0 - SDR 100 nits (Rec.709)` unless set, or `Un-tone-mapped` to leave the light "
        "as it is.\n\n"
        "The picture's colour is read as premultiplied by its alpha, as Scene Render writes it: "
        "each pixel is transformed as the colour it is of, and its coverage kept.\n\n"
        "The config is the project's, OCIO's ACES studio config unless the project names "
        "another, followed as soon as the project names a new one or its file changes.\n\n"
        "A new colour space, display or view builds its transform off the frame, and nothing is "
        "handed on until it is ready."
    ),
)
@node(execution="reactive")
def OutputTransform(
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(PICTURE_FORMAT),
            StreamDelivery("newest"),
            Description("The scene-linear picture to take to a display"),
            Label("Picture"),
        ]
    ],
    display: Input[
        Annotated[
            str,
            Description("The display, by its name in the config"),
            Label("Display"),
            PinControl("ocio_display"),
        ]
    ] = Input(DEFAULT_DISPLAY),
    view: Input[
        Annotated[
            str,
            Description("The view onto the display, by its name in the config"),
            Label("View"),
            PinControl("ocio_view"),
        ]
    ] = Input(DEFAULT_VIEW),
    displayed: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(DISPLAY_FORMAT),
            Description("The picture in display colour, at its size"),
            Label("Displayed"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Takes each frame of `picture` to `display` through `view` into `displayed`, once the
    transform from the colour space the frame names is built."""
    followed = FollowedColourConfig(ctx.stream_project_directory)
    transforms = ocio_gpu.TransformsDrawnFromTheFrame(
        "Output transform", DISPLAY_FORMAT, "output-transform", MOST_TRANSFORMS_KEPT
    )
    output_ring = NodeOutputTextureRing(DISPLAY_FORMAT, _DRAWN_AND_SAMPLED_USAGE)

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = picture.read()
        if frame is None:
            return
        try:
            followed_config = followed.opened()
        except ValueError as why:
            transforms.report_why_nothing_is_handed_on(frame_ctx, str(why))
            return
        transforms.draw_through_the_display_view(
            frame_ctx,
            frame,
            frame.colour.space or UNNAMED_PICTURE_SPACE,
            (display.get(), view.get()),
            followed_config,
            output_ring,
            displayed,
        )

    return each_frame
