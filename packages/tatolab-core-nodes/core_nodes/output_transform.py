# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`OutputTransform`: a scene-linear picture taken to a display through a view of an OCIO
config, the step from light to display color, with the shader OpenColorIO writes for it.

The picture names the color space it is in, and OCIO converts from there, so a picture in
Linear Rec.709 and one in ACEScg each reach the display right. The transform depends on that
name, which arrives with the frame, so its kernel is asked for from the frame and built off it:
until it is ready, nothing is handed on.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated, Any

from tatolab.sdk import (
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

from ._pictures_named_for_one_import import FrameProgramRefused, PicturesNamedForOneImport

from tatolab.sdk.color_config import DEFAULT_DISPLAY, DEFAULT_VIEW, FollowedColorConfig

from tatolab.sdk import ocio_gpu
from tatolab.sdk.ocio_gpu import display_color, display_view_transform

__all__ = ["DEFAULT_DISPLAY", "DEFAULT_VIEW", "OutputTransform", "display_color", "display_view_transform"]

#: The color space a picture that names none is read as: Scene Render's working space.
UNNAMED_PICTURE_SPACE = "Linear Rec.709 (sRGB)"

PICTURE_FORMAT = "rgba16_float"
DISPLAY_FORMAT = "rgba8_unorm"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
#: How many transforms it keeps built, one for each color space, display and view it was asked
#: for lately, so switching back and forth builds nothing again.
MOST_TRANSFORMS_KEPT = 4


class _DisplayViewProgram:
    """The frame program that draws each picture through a transform into the next texture of
    `output_ring`: a frame names its picture and its size alone, and another transform or picture
    format declares it again."""

    def __init__(self, output_ring: NodeOutputTextureRing) -> None:
        self._output_ring = output_ring
        self._program: Any = None
        self._picture_imported: Any = None
        # The transform and the picture format it is declared for; `None` where the next frame
        # declares it.
        self._declared_for: "tuple[ocio_gpu.RequestedOcioTransform, str] | None" = None
        self.pictures = PicturesNamedForOneImport()

    def draw(
        self, frame_ctx: RuntimeContextLimitedAccess, transform: ocio_gpu.RequestedOcioTransform, picture: Texture
    ) -> "tuple[Any, int] | None":
        """Draw `picture` through `transform`, and answer the texture drawn into and the time of
        the picture drawn. A `picture` of a node on another rate that the GPU still writes is not
        waited for: the one before it is drawn, answered as `None` where it was drawn before, and
        `pictures` has `picture` named again."""
        if self._program is None:
            self._program = frame_ctx.gpu_limited_access.frame_program("output-transform")
        declared_for = self._declared_for
        if declared_for is None or declared_for[0] is not transform or declared_for[1] != picture.format:
            self._declare(transform, picture)
        try:
            with self._program.frame() as this_frame:
                this_frame.set_extent(picture.width, picture.height)
                self.pictures.name(this_frame, self._picture_imported, picture)
        except Exception as failure:
            self.pictures.the_frame_failed()
            if isinstance(failure, FrameProgramRefused):
                # A program the engine invalidated is refused every frame until it is declared again.
                self._declared_for = None
            raise
        for completed in this_frame.gpu_times_of_completed_ticks:
            frame_ctx.report_timing(
                "output transform", sum(milliseconds for _, milliseconds in completed.gpu_time_of_each_pass)
            )
        read = self.pictures.picture_read_by(this_frame, self._picture_imported)
        if read.is_read_again:
            return None
        return self._program.exported(self._output_ring), read.timestamp_ns

    def _declare(self, transform: ocio_gpu.RequestedOcioTransform, picture: Texture) -> None:
        """Declare the program to draw pictures of `picture`'s format through `transform`, whose
        live values are declared as they are: nothing sets them."""
        self._declared_for = None
        with self._program.declare(extent=(picture.width, picture.height)) as declaration:
            imported = declaration.imported("picture", "texture", picture.format, ["texture_binding"])
            declaration.draw(
                transform.kernel,
                **transform.draw_arguments(
                    imported,
                    declaration.export_of_the_extent(self._output_ring),
                    declaration.of_the_extent(),
                ),
            )
        self._picture_imported = imported
        self._declared_for = (transform, picture.format)


@node.meta(
    category="Color",
    description=(
        "Take a scene-linear picture to a display: the light a renderer or a camera's footage "
        "holds, through a view of the project's OCIO config, into an 8-bit picture for a "
        "screen. OpenColorIO writes the shader. Link Scene Render's `scene_linear` to "
        "`picture`.\n\n"
        "The picture names the color space it is in, and the transform converts from there; "
        "one that names none is read as Linear Rec.709. A picture in a camera's log space "
        "decoded from video levels is first taken back to the code values the camera recorded. `display` and `view` pick the screen and "
        "the look of the step to it, by their names in the config: `sRGB - Display` and "
        "`ACES 2.0 - SDR 100 nits (Rec.709)` unless set, or `Un-tone-mapped` to leave the light "
        "as it is.\n\n"
        "The picture's color is read as premultiplied by its alpha, as Scene Render writes it: "
        "each pixel is transformed as the color it is of, and its coverage kept.\n\n"
        "The config is the project's, OCIO's ACES studio config unless the project names "
        "another, followed as soon as the project names a new one or its file changes.\n\n"
        "A new color space, display or view builds its transform off the frame, and nothing is "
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
            Description("The picture in display color, at its size"),
            Label("Displayed"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Takes each frame of `picture` to `display` through `view` into `displayed`, once the
    transform from the color space the frame names is built."""
    followed = FollowedColorConfig(ctx.project_directory)
    transforms = ocio_gpu.TransformsDrawnFromTheFrame(
        "Output transform", DISPLAY_FORMAT, "output-transform", MOST_TRANSFORMS_KEPT
    )
    program = _DisplayViewProgram(NodeOutputTextureRing(DISPLAY_FORMAT, _DRAWN_AND_SAMPLED_USAGE))

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = program.pictures.picture_to_name(picture.read())
        if frame is None:
            return
        try:
            config_known_by, config = followed.opened()
        except ValueError as why:
            transforms.report_why_nothing_is_handed_on(frame_ctx, str(why))
            return
        space = frame.color.space or UNNAMED_PICTURE_SPACE
        to_display, through_view = display.get(), view.get()

        def transform_of() -> "tuple[Any, str]":
            transform = ocio_gpu.display_view_transform(config, space, to_display, through_view)
            return ocio_gpu.from_the_recorded_code_values(config, space, frame.color, transform), ""

        ready = transforms.ready_transform(
            frame_ctx,
            (config_known_by, getattr(frame.color, "range", None), space, to_display, through_view),
            config,
            transform_of,
            f"its transform to {to_display} through {through_view} is still being built",
        )
        if ready is None:
            return
        drawn = program.draw(frame_ctx, ready[0], frame)
        if drawn is None:
            return
        texture, timestamp_ns = drawn
        transforms.hand_on(displayed, texture, display_color(config, to_display, through_view), timestamp_ns)

    return each_frame
