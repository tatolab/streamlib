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
from pathlib import Path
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
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

from . import ocio_transform
from .output_transform import DEFAULT_DISPLAY, DEFAULT_VIEW, STUDIO_CONFIG, UNNAMED_PICTURE_SPACE, display_colour

__all__ = ["ColourTransform", "colour_transform_of", "config_named"]

#: What the node does: convert between two colour spaces, take the picture to a display through a
#: view, or give it a look.
Change = Literal["colour space", "display and view", "look"]

PICTURE_FORMATS = ("rgba16_float", "rgba8_unorm")
OUTPUT_FORMAT = "rgba16_float"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
DEFAULT_DESTINATION = "ACEScg"


def config_file(name: str, project_directory: str) -> "Path | None":
    """The project's config file `name` names by its path inside the project; `None` for one of
    OCIO's built-in configs, named by its `ocio://` name. Raises `ValueError` for a path that
    leaves the project or holds no file."""
    if name.startswith("ocio://"):
        return None
    project = Path(project_directory).resolve()
    path = (project / name).resolve()
    if not path.is_relative_to(project):
        raise ValueError(f"the OCIO config {name} is not inside the project")
    if not path.is_file():
        raise ValueError(f"there is no OCIO config at {path}")
    return path


def config_named(name: str, project_directory: str) -> Any:
    """The OCIO config `name` names: one of OCIO's built-in configs by its `ocio://` name, or a
    config file by its path inside the project. Raises `ValueError` saying why where none
    opens."""
    path = config_file(name, project_directory)
    opened = name if path is None else str(path)
    try:
        return OCIO.Config.CreateFromFile(opened)
    except OCIO.Exception as why:
        raise ValueError(f"the OCIO config {opened} does not open: {why}") from why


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
        "the picture handed on names the colour space it is in.\n\n"
        "`config` is OCIO's ACES studio config unless set: name another built-in config by its "
        "`ocio://` name, or a config file by its path in the project, such as "
        "`colour/config.ocio`, read again whenever the file changes.\n\n"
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
        ]
    ] = Input(""),
    destination: Input[
        Annotated[str, Description("The colour space to convert to, or a look ends in"), Label("Destination")]
    ] = Input(DEFAULT_DESTINATION),
    display: Input[Annotated[str, Description("The display, by its name in the config"), Label("Display")]] = Input(
        DEFAULT_DISPLAY
    ),
    view: Input[Annotated[str, Description("The view onto the display, by its name in the config"), Label("View")]] = Input(
        DEFAULT_VIEW
    ),
    look: Input[Annotated[str, Description("The look to apply, by its name in the config"), Label("Look")]] = Input(""),
    config: Input[
        Annotated[
            str,
            Description("The OCIO config: a built-in one by its ocio:// name, or a file by its path in the project"),
            Label("Config"),
        ]
    ] = Input(STUDIO_CONFIG),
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
    project_directory = ctx.stream_project_directory
    transforms = ocio_transform.TransformsDrawnFromTheFrame("Colour transform", OUTPUT_FORMAT, "colour-transform")
    output_ring = NodeOutputTextureRing(OUTPUT_FORMAT, _DRAWN_AND_SAMPLED_USAGE)
    # The config last opened or refused, by its name and its file's change time, and why it was
    # refused, so a config that does not open is not read again each frame.
    opened: "tuple[tuple[str, float | None], Any, str | None] | None" = None
    # Colour spaces the runtime cannot name on a picture, warned about once each.
    unnamed: "set[str]" = set()

    def config_of(name: str) -> "tuple[tuple[str, float | None], Any]":
        """The config `name` names, opened again once its file changes, and what it is known by.
        Raises `ValueError` saying why where it does not open."""
        nonlocal opened
        try:
            path = config_file(name, project_directory)
        except ValueError:
            path = None
        changed_at = path.stat().st_mtime if path is not None else None
        known_by = (name, changed_at)
        if opened is None or opened[0] != known_by:
            try:
                opened = (known_by, config_named(name, project_directory), None)
            except ValueError as why:
                opened = (known_by, None, str(why))
        if opened[2] is not None:
            raise ValueError(opened[2])
        return known_by, opened[1]

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = picture.read()
        if frame is None:
            return
        try:
            config_known_by, wanted_config = config_of(config.get())
        except ValueError as why:
            transforms.report_why_nothing_is_handed_on(frame_ctx, str(why))
            return
        space = source.get() or frame.colour.space or UNNAMED_PICTURE_SPACE
        change_asked = (change.get(), space, destination.get(), display.get(), view.get(), look.get())
        ready = transforms.ready_transform(
            frame_ctx,
            (config_known_by, *change_asked),
            wanted_config,
            lambda: colour_transform_of(wanted_config, *change_asked),
            f"its {change.get()} transform is still being built",
        )
        if ready is None:
            return
        transform, named = ready
        output = output_ring.next_texture_for_this_frame(frame_ctx.gpu_limited_access, frame.width, frame.height)
        transforms.draw(frame_ctx, transform, frame, output, "colour transform")
        try:
            changed.write(TextureToWrite.of_texture(output, ColorInfo(space=named)), timestamp_ns=frame.timestamp_ns)
        except ValueError:
            # A colour space of the project's own config that the runtime has no name for.
            if named not in unnamed:
                unnamed.add(named)
                log.warning(f"Colour transform hands its picture on naming no colour space: the runtime cannot name {named!r}")
            changed.write(TextureToWrite.of_texture(output, ColorInfo()), timestamp_ns=frame.timestamp_ns)

    return each_frame
