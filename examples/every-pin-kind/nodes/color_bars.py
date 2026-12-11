# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Two nodes whose Texture pins each state one format: BGRA bars out, RGBA bars in.

`BgraColorBars` writes four bars of known colors as `bgra8_unorm` and `ColorBarsCheck` takes
only `rgba8_unorm`, so a link between them connects through the runtime's `TextureFormatConvert`.
`ColorBarsCheck` reads each bar's middle pixel back and raises on one that is not the color
written.
"""

from __future__ import annotations

from typing import Annotated, Callable

from tatolab.stream import (
    ColorInfo,
    Description,
    Input,
    InputPin,
    Label,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    monotonic_now_ns,
    node,
)

#: The color of each bar from left to right, as red, green, blue and alpha bytes. The last bar
#: has unequal red and blue, so a frame read with them swapped fails it as well as the first two.
COLOR_BARS_RGBA = (
    (255, 0, 0, 255),
    (0, 255, 0, 255),
    (0, 0, 255, 255),
    (255, 128, 0, 255),
)

COLOR_BARS_FRAME_COLOR = ColorInfo(primaries="bt709", transfer="srgb", range="full")


def color_bar_of_column(column: int, frame_width: int) -> int:
    """Which bar column `column` of a frame `frame_width` wide falls in."""
    return min(column * len(COLOR_BARS_RGBA) // frame_width, len(COLOR_BARS_RGBA) - 1)


def first_column_of_color_bar(bar: int, frame_width: int) -> int:
    """The first column `color_bar_of_column` puts in bar `bar` of a frame `frame_width` wide."""
    return -(-bar * frame_width // len(COLOR_BARS_RGBA))


def middle_column_of_color_bar(bar: int, frame_width: int) -> int:
    """The column in the middle of the columns `color_bar_of_column` puts in bar `bar`."""
    last_column = first_column_of_color_bar(bar + 1, frame_width) - 1
    return (first_column_of_color_bar(bar, frame_width) + last_column) // 2


def refuse_a_width_narrower_than_the_color_bars(frame_width: int) -> None:
    """Raise unless a frame `frame_width` wide gives each bar a column of its own."""
    if frame_width < len(COLOR_BARS_RGBA):
        raise ValueError(
            f"a frame {frame_width} wide is narrower than its {len(COLOR_BARS_RGBA)} color bars"
        )

@node.meta(
    category="Every pin kind",
    description="Four bars of known colors, written as bgra8_unorm pictures.",
)
@node(execution="continuous", interval_ms=33)
def BgraColorBars(
    *,
    width: Input[
        Annotated[
            int,
            NumberRange(minimum=len(COLOR_BARS_RGBA)),
            Description("Each frame's width in pixels, at least one per bar."),
        ]
    ] = Input(320),
    height: Input[
        Annotated[int, NumberRange(minimum=1), Description("Each frame's height in pixels.")]
    ] = Input(180),
    bars: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats("bgra8_unorm"),
            Description("The color bars, as bgra8_unorm pictures"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """The same four color bars in every frame, each frame `bgra8_unorm`, at the size its
    inputs hold from the next frame on."""
    frame_ring = NodeOutputTextureRing("bgra8_unorm", ["texture_binding"])

    def each_frame(runtime_context: RuntimeContextLimitedAccess) -> None:
        frame_width = width.get()
        frame_height = height.get()
        refuse_a_width_narrower_than_the_color_bars(frame_width)
        try:
            frame_texture = frame_ring.next_texture_for_this_frame(
                runtime_context.gpu_limited_access, frame_width, frame_height
            )
        except RuntimeError as refusal:
            log.warn("BgraColorBars dropped a frame", error=str(refusal))
            return
        frame_texture.lock(read_only=False)
        try:
            pixels = frame_texture.as_numpy()
            for column in range(frame_width):
                red, green, blue, alpha = COLOR_BARS_RGBA[
                    color_bar_of_column(column, frame_width)
                ]
                pixels[:, column] = (blue, green, red, alpha)
        finally:
            frame_texture.unlock()
        bars.write(
            TextureToWrite.of_texture(frame_texture, COLOR_BARS_FRAME_COLOR),
            timestamp_ns=monotonic_now_ns(),
        )

    return each_frame


@node.meta(
    category="Every pin kind",
    description="Reads the color bars back as rgba8_unorm pictures and raises on a bar that is not the color written.",
)
@node(execution="reactive")
def ColorBarsCheck(
    *,
    report_every_frames: Input[
        Annotated[int, NumberRange(minimum=1), Description("How many frames between two reports."), Label("Report every N frames")]
    ] = Input(30),
    bars: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats("rgba8_unorm"),
            StreamDelivery("newest"),
            Description("The color bars, as rgba8_unorm pictures"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """A check of the middle pixel of each color bar: a wrong one raises, and the count of
    frames checked is logged every `report_every_frames` frames."""
    frames_checked = 0

    def each_frame(runtime_context: RuntimeContextLimitedAccess) -> None:
        nonlocal frames_checked
        frame = bars.read()
        if frame is None:
            return
        refuse_a_width_narrower_than_the_color_bars(frame.width)
        with frame.cpu() as pixels:
            middle_row = frame.height // 2
            read_back = [
                tuple(int(channel) for channel in pixels[middle_row, column])
                for column in (
                    middle_column_of_color_bar(bar, frame.width)
                    for bar in range(len(COLOR_BARS_RGBA))
                )
            ]
        if read_back != list(COLOR_BARS_RGBA):
            raise RuntimeError(
                f"color bars read back wrong from a {frame.format} picture: "
                f"{read_back}, written {list(COLOR_BARS_RGBA)}"
            )
        frames_checked += 1
        if frames_checked % max(1, report_every_frames.get()) == 0:
            log.info(
                "color bars read back right",
                format=frame.format,
                frames_checked=frames_checked,
            )

    return each_frame
