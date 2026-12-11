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
from typing import Annotated, Any

import PyOpenColorIO as OCIO
from tatolab.stream import (
    ColorInfo,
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

__all__ = ["DEFAULT_DISPLAY", "DEFAULT_VIEW", "OutputTransform"]

#: The colour space a picture that names none is read as: Scene Render's working space.
UNNAMED_PICTURE_SPACE = "Linear Rec.709 (sRGB)"

PICTURE_FORMAT = "rgba16_float"
DISPLAY_FORMAT = "rgba8_unorm"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
#: How many transforms it keeps built, one for each colour space, display and view it was asked
#: for lately, so switching back and forth builds nothing again.
MOST_TRANSFORMS_KEPT = 4


def display_view_transform(config: Any, space: str, display: str, view: str) -> Any:
    """OCIO's transform from `space` to `display` through `view` in `config`. Raises
    `ValueError` naming what the config holds where it holds no such colour space, display or
    view."""
    if config.getColorSpace(space) is None:
        raise ValueError(f"the picture is in {space!r}, a colour space the config does not hold")
    displays = list(config.getDisplays())
    if display not in displays:
        raise ValueError(f"the config has no display {display!r}; it has {', '.join(displays)}")
    views = list(config.getViews(display))
    if view not in views:
        raise ValueError(f"the display {display!r} has no view {view!r}; it has {', '.join(views)}")
    return OCIO.DisplayViewTransform(src=space, display=display, view=view)


def display_colour(config: Any, display: str, view: str) -> ColorInfo:
    """The colour of the picture `view` on `display` writes: the display's colour space by name,
    and for an sRGB display, its H.273 axes."""
    space = config.getDisplayViewColorSpaceName(display, view)
    if space == OCIO.OCIO_VIEW_USE_DISPLAY_NAME:
        # A view shared by every display writes the display's own colour space.
        space = display
    if space == "sRGB - Display":
        return ColorInfo(primaries="bt709", transfer="srgb", range="full", space=space)
    return ColorInfo(range="full", space=space or None)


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
            config_known_by, config = followed.opened()
        except ValueError as why:
            transforms.report_why_nothing_is_handed_on(frame_ctx, str(why))
            return
        space, wanted_display, wanted_view = frame.colour.space or UNNAMED_PICTURE_SPACE, display.get(), view.get()
        ready = transforms.ready_transform(
            frame_ctx,
            (config_known_by, getattr(frame.colour, "range", None), space, wanted_display, wanted_view),
            config,
            lambda: (
                ocio_gpu.from_the_recorded_code_values(
                    config, space, frame.colour, display_view_transform(config, space, wanted_display, wanted_view)
                ),
                "",
            ),
            f"its transform to {wanted_display} through {wanted_view} is still being built",
        )
        if ready is None:
            return
        output = output_ring.next_texture_for_this_frame(frame_ctx.gpu_limited_access, frame.width, frame.height)
        transforms.draw(frame_ctx, ready[0], frame, output, "output transform")
        transforms.hand_on(displayed, output, display_colour(config, wanted_display, wanted_view), frame.timestamp_ns)

    return each_frame
