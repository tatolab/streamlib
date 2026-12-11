# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`ColourTransform`: a picture converted from one colour space to another, taken through a
display and view, or given a look, from an OCIO config, with the shader OpenColorIO writes for it.

It reads the colour space the picture names unless told otherwise, and names the one it hands on,
so a node after it knows what it holds. The transform depends on the frame's name, so its kernel
is asked for from the frame and built off it; until it is ready, nothing is handed on.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated, Any, Literal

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

from tatolab.stream import ocio_gpu
from tatolab.stream.colour_config import FollowedColourConfig

from .output_transform import DEFAULT_DISPLAY, DEFAULT_VIEW, UNNAMED_PICTURE_SPACE, display_colour

__all__ = ["ColourTransform", "colour_transform_of"]

#: What the node does: convert between two colour spaces, take the picture to a display through a
#: view, or give it a look.
Change = Literal["colour space", "display and view", "look"]

PICTURE_FORMATS = ("rgba16_float", "rgba8_unorm")
OUTPUT_FORMAT = "rgba16_float"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
DEFAULT_DESTINATION = "ACEScg"


def _raise_unless_the_config_holds(kind: str, name: str, names: "list[str]") -> None:
    """Raise `ValueError` naming what the config holds where `name` is not among `names`."""
    if name not in names:
        shown = ", ".join(names[:20]) + (f" and {len(names) - 20} more" if len(names) > 20 else "")
        raise ValueError(f"the config has no {kind} {name!r}; it has {shown}")


def colour_transform_of(
    config: Any, change: Change, source: str, destination: str, display: str, view: str, look: str
) -> "tuple[Any, str]":
    """OCIO's transform in `config` doing `change` to a picture in `source`, and the colour space
    it hands on: to `destination`; to `display` through `view`; or through `look`, ending in
    `destination`. Raises `ValueError` naming what the config holds for a name it does not."""
    spaces = list(config.getColorSpaceNames())
    _raise_unless_the_config_holds("colour space", source, spaces)
    if change == "display and view":
        _raise_unless_the_config_holds("display", display, list(config.getDisplays()))
        _raise_unless_the_config_holds("view", view, list(config.getViews(display)))
        named = display_colour(config, display, view).space or display
        return OCIO.DisplayViewTransform(src=source, display=display, view=view), named
    _raise_unless_the_config_holds("colour space", destination, spaces)
    if change == "look":
        _raise_unless_the_config_holds("look", look, list(config.getLookNames()))
        return OCIO.LookTransform(src=source, dst=destination, looks=look), destination
    return OCIO.ColorSpaceTransform(src=source, dst=destination), destination


@node.meta(
    category="Color",
    description=(
        "Change a picture's colour the way a colourist does, with OpenColorIO: convert it from "
        "one colour space to another, take it to a display through a view, or give it a look, "
        "each named as the config names it. OpenColorIO writes the shader, and it runs on the "
        "GPU every frame.\n\n"
        "`change` picks which. `colour space` converts to `destination` (ACEScg unless set); "
        "`display and view` takes the picture to `display` through `view`; `look` applies "
        "`look` and ends in `destination`. The picture is read as in the colour space it names, "
        "or Linear Rec.709 for a float picture that names none, unless `source` names another; "
        "the picture handed on names the colour space it is in. A picture in a camera's log "
        "space decoded from video levels, as a decoder naming S-Log3 hands it on, is first taken "
        "back to the code values the camera recorded, on which its curve is defined.\n\n"
        "The config is the project's, OCIO's ACES studio config unless the project names "
        "another, followed as soon as the project names a new one. `config` names this node's "
        "own instead: another built-in config by its `ocio://` name, or a config file by its "
        "path in the project, such as `colour/config.ocio`. A config file is read again "
        "whenever it changes.\n\n"
        "The picture handed on is 16-bit float, so nothing is clipped or rounded between "
        "transforms; take it to an 8-bit node through an Output transform. Its colour is read as "
        "premultiplied by its alpha, as Scene Render writes it. A new transform builds off the "
        "frame, and nothing is handed on until it is ready."
    ),
)
@node(execution="reactive")
def ColourTransform(
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(*PICTURE_FORMATS),
            StreamDelivery("newest"),
            Description("The picture to change"),
            Label("Picture"),
        ]
    ],
    change: Input[Annotated[Change, Description("What to do to the picture"), Label("Change")]] = Input("colour space"),
    source: Input[
        Annotated[
            str,
            Description("The colour space the picture is in; with none, the one the picture names"),
            Label("Source"),
            PinControl("ocio_colour_space"),
        ]
    ] = Input(""),
    destination: Input[
        Annotated[
            str,
            Description("The colour space to convert to, or a look ends in"),
            Label("Destination"),
            PinControl("ocio_colour_space"),
        ]
    ] = Input(DEFAULT_DESTINATION),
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
    look: Input[
        Annotated[
            str,
            Description("The look to apply, by its name in the config"),
            Label("Look"),
            PinControl("ocio_look"),
        ]
    ] = Input(""),
    config: Input[
        Annotated[
            str,
            Description(
                "This node's own OCIO config, a built-in one by its ocio:// name or a file by its "
                "path in the project; with none, the project's"
            ),
            Label("Config"),
        ]
    ] = Input(""),
    changed: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(OUTPUT_FORMAT),
            Description("The picture changed, in 16-bit float, naming its colour space"),
            Label("Changed"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Changes each frame of `picture` as the inputs say into `changed`, once the transform from
    the colour space the frame is in is built."""
    followed = FollowedColourConfig(ctx.stream_project_directory)
    transforms = ocio_gpu.TransformsDrawnFromTheFrame("Colour transform", OUTPUT_FORMAT, "colour-transform")
    output_ring = NodeOutputTextureRing(OUTPUT_FORMAT, _DRAWN_AND_SAMPLED_USAGE)

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = picture.read()
        if frame is None:
            return
        try:
            config_known_by, wanted_config = followed.opened(config.get())
        except ValueError as why:
            transforms.report_why_nothing_is_handed_on(frame_ctx, str(why))
            return
        space = source.get() or frame.colour.space or UNNAMED_PICTURE_SPACE
        change_asked = (change.get(), space, destination.get(), display.get(), view.get(), look.get())
        frame_colour = frame.colour

        def transform_of() -> "tuple[Any, str]":
            transform, named = colour_transform_of(wanted_config, *change_asked)
            return ocio_gpu.from_the_recorded_code_values(wanted_config, space, frame_colour, transform), named

        ready = transforms.ready_transform(
            frame_ctx,
            (config_known_by, getattr(frame_colour, "range", None), *change_asked),
            wanted_config,
            transform_of,
            f"its {change.get()} transform is still being built",
        )
        if ready is None:
            return
        transform, named = ready
        output = output_ring.next_texture_for_this_frame(frame_ctx.gpu_limited_access, frame.width, frame.height)
        transforms.draw(frame_ctx, transform, frame, output, "colour transform")
        transforms.hand_on(changed, output, ColorInfo(space=named), frame.timestamp_ns)

    return each_frame
