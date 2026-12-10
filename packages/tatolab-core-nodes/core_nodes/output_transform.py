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
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    node,
)

from . import ocio_transform

__all__ = ["DEFAULT_DISPLAY", "DEFAULT_VIEW", "OutputTransform", "STUDIO_CONFIG"]

#: The config the transform is written from: OCIO's built-in ACES studio config, at the version
#: the runtime names colour spaces by, so a newer OCIO changes no picture.
STUDIO_CONFIG = "ocio://studio-config-v5.0.0_aces-v2.1_ocio-v2.6"
DEFAULT_DISPLAY = "sRGB - Display"
DEFAULT_VIEW = "ACES 2.0 - SDR 100 nits (Rec.709)"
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
        "holds, through a view of OCIO's ACES studio config, into an 8-bit picture for a "
        "screen. OpenColorIO writes the shader. Link Scene Render's `scene_linear` to "
        "`picture`.\n\n"
        "The picture names the colour space it is in, and the transform converts from there; "
        "one that names none is read as Linear Rec.709. `display` and `view` pick the screen and "
        "the look of the step to it, by their names in the config: `sRGB - Display` and "
        "`ACES 2.0 - SDR 100 nits (Rec.709)` unless set, or `Un-tone-mapped` to leave the light "
        "as it is.\n\n"
        "The picture's colour is read as premultiplied by its alpha, as Scene Render writes it: "
        "each pixel is transformed as the colour it is of, and its coverage kept.\n\n"
        "A new colour space, display or view builds its transform off the frame, and nothing is "
        "handed on until it is ready."
    ),
)
@node(execution="reactive")
def OutputTransform(
    *,
    picture: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(PICTURE_FORMAT),
            StreamDelivery("newest"),
            Description("The scene-linear picture to take to a display"),
            Label("Picture"),
        ]
    ],
    display: Input[Annotated[str, Description("The display, by its name in the config"), Label("Display")]] = Input(
        DEFAULT_DISPLAY
    ),
    view: Input[Annotated[str, Description("The view onto the display, by its name in the config"), Label("View")]] = Input(
        DEFAULT_VIEW
    ),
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
    config = OCIO.Config.CreateFromFile(STUDIO_CONFIG)
    # Each transform asked for, by the colour space, display and view it is for, the last asked
    # for last.
    transforms: "dict[tuple[str, str, str], ocio_transform.RequestedOcioTransform]" = {}
    output_ring = NodeOutputTextureRing(DISPLAY_FORMAT, _DRAWN_AND_SAMPLED_USAGE)
    not_ready: "str | None" = None

    def report_why_nothing_is_handed_on(ctx: RuntimeContextLimitedAccess, why: "str | None") -> None:
        nonlocal not_ready
        if why != not_ready:
            if why is None:
                ctx.report_ready()
            else:
                ctx.report_not_ready(f"Output transform hands nothing on: {why}")
            not_ready = why

    def transform_for(ctx: RuntimeContextLimitedAccess, space_display_view: "tuple[str, str, str]") -> Any:
        kept = transforms.pop(space_display_view, None)
        if kept is None:
            kept = ocio_transform.RequestedOcioTransform(
                ctx.gpu_limited_access,
                config,
                display_view_transform(config, *space_display_view),
                DISPLAY_FORMAT,
                label="output-transform",
                premultiplied=True,
            )
            while len(transforms) >= MOST_TRANSFORMS_KEPT:
                transforms.pop(next(iter(transforms))).close()
        transforms[space_display_view] = kept
        return kept

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        frame = picture.read()
        if frame is None:
            return
        space, wanted_display, wanted_view = frame.colour.space or UNNAMED_PICTURE_SPACE, display.get(), view.get()
        try:
            transform = transform_for(ctx, (space, wanted_display, wanted_view))
        except (ValueError, OCIO.Exception) as why:
            report_why_nothing_is_handed_on(ctx, str(why))
            return
        gpu = ctx.gpu_limited_access
        if transform.refusal is not None:
            report_why_nothing_is_handed_on(ctx, f"the GPU refused its transform: {transform.refusal}")
            return
        if not transform.ready(gpu):
            report_why_nothing_is_handed_on(ctx, f"its transform to {wanted_display} through {wanted_view} is still being built")
            return
        report_why_nothing_is_handed_on(ctx, None)
        extent = (frame.width, frame.height)
        output = output_ring.next_texture_for_this_frame(gpu, frame.width, frame.height)
        with gpu.graphics_draw_batch() as batch:
            batch.draw(transform.kernel, **transform.draw_arguments(frame.surface_id, output, extent))
        gpu_times = batch.gpu_time_of_each_draw_ms
        if gpu_times is not None:
            ctx.report_timing("output transform", sum(gpu_times))
        displayed.write(
            TextureToWrite.of_texture(output, display_colour(config, wanted_display, wanted_view)),
            timestamp_ns=frame.timestamp_ns,
        )

    return each_frame
