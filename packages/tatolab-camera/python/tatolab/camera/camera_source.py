# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`CameraSource`: a camera whose every frame is a picture on the GPU.

The node's body lends the `video` output to this wheel's Rust once, and its one
computed value is the open camera: the Rust opens it and adopts each capture
buffer once through the module host table — a V4L2 driver buffer exported as a
DMA-BUF on Linux, an AVFoundation IOSurface on macOS — and per frame converts
it on the GPU into a texture from the node's output pool, with no CPU copy, and
publishes an Image frame in its slot. On Windows, Media Foundation decodes each
frame into ordinary memory, which is uploaded into that texture. Python runs
only when an input changes, never at frame cadence.
"""

from __future__ import annotations

import sys
from typing import Annotated

from tatolab.sdk import (
    FormerlyNamed,
    Description,
    Input,
    Label,
    NumberRange,
    OutputPin,
    PinControl,
    RuntimeContextFullAccess,
    Texture,
    TexturePixelFormats,
    computed,
    log,
    node,
)

from . import _camera_native

VIDEO_OUTPUT_PORT = "video"
CONVERTED_FRAME_TEXTURE_FORMAT = "rgba8_unorm"

if sys.platform == "darwin":
    _CameraCapture = _camera_native.AvFoundationZeroCopyCameraCapture
elif sys.platform == "win32":
    _CameraCapture = _camera_native.MediaFoundationCameraCapture
else:
    _CameraCapture = _camera_native.V4l2ZeroCopyCameraCapture


def _log_the_camera_opened(capture: "_CameraCapture") -> None:
    if sys.platform != "linux":
        log.info(
            f"CameraSource: {capture.device_name} ({capture.device_id}) opened in "
            f"{capture.fourcc} {capture.width}x{capture.height} at "
            f"{capture.nominal_frames_per_second} fps"
        )
        return
    log.info(
        f"CameraSource: {capture.device_path} ({capture.card_name}) opened in "
        f"{capture.fourcc} {capture.width}x{capture.height} at "
        f"{capture.nominal_frames_per_second} fps, {capture.bytes_per_line} bytes "
        f"a row, color primaries={capture.colour_primaries} "
        f"transfer={capture.color_transfer} matrix={capture.color_matrix} "
        f"range={capture.color_range}"
    )


@node.meta(
    description=(
        "Captures a camera — V4L2 on Linux, AVFoundation on macOS, Media Foundation on Windows — "
        "and publishes each frame as an RGBA picture on the GPU, with no CPU copy on Linux and "
        "macOS. On macOS a project someone opens asks for camera access "
        "without waiting, and frames begin once the user allows it; a project the runtime opens "
        "again on its own as it starts never asks, and its camera fails to open until access has "
        "been answered."
    ),
)
@node(execution="manual", paced_by_real_time=True)
def CameraSource(
    *,
    device_id: Input[
        Annotated[
            str | None,
            PinControl("video_capture_device"),
            Description(
                "A camera as the runtime's `list_video_capture_devices` lists it: a V4L2 node "
                "such as `/dev/video0` on Linux, an AVFoundation camera's unique ID on macOS, a "
                "camera's symbolic link on Windows. Unset or empty: the first camera found, on "
                "macOS the built-in one first."
            ),
        ]
    ] = Input(None),
    max_width: Input[
        Annotated[int, NumberRange(minimum=1), Description("The widest frame size negotiated.")]
    ] = Input(1920),
    max_height: Input[
        Annotated[int, NumberRange(minimum=1), Description("The tallest frame size negotiated.")]
    ] = Input(1080),
    output_pool_rotation_depth: Input[
        Annotated[
            int,
            NumberRange(minimum=1),
            Description(
                "How many converted frames the output pool rotates before reusing a free slot."
            ),
            Label("Frame pool size"),
        ]
    ] = Input(4),
    input_color_space: Input[
        Annotated[
            str,
            Description(
                "The color space the camera shoots in, by its name in OCIO's ACES studio config, "
                "such as `S-Log3 S-Gamut3.Cine`: each frame names it, so the next transform reads "
                "it as what it is. Unset, a frame names none"
            ),
            Label("Input color space"),
            PinControl("picture_color_space"),
            FormerlyNamed("input_colour_space"),
        ]
    ] = Input(""),
    video: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(CONVERTED_FRAME_TEXTURE_FORMAT),
            Description("RGBA frames from the camera, each color as captured"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> None:
    """A camera, published as RGBA pictures.

    The open camera is a computed value: a change to any input closes the capture it has and
    opens the camera again while the project runs, so two captures never publish on `video` at
    once. A camera that fails to open, or stops serving the node after it opened, shows on the
    node, and the runtime opens it again with doubling waits until it is back.

    `input_color_space` names the color space the camera shoots in, such as
    `S-Log3 S-Gamut3.Cine`, on every frame, so the next transform reads it as what it is.
    """
    del video  # Lent to the native half, which publishes on it.
    module_host_table = ctx.open_module_host_table(output_ports=[VIDEO_OUTPUT_PORT])

    open_now: "list[_CameraCapture]" = []

    def open_the_camera() -> "_CameraCapture":
        # A name the table lacks is refused before the capture running now is closed.
        _camera_native.refuse_a_color_space_the_table_lacks(input_color_space.get())
        # The capture this one replaces closes first, so two cameras never publish on `video`.
        while open_now:
            open_now.pop().close()
        capture = _CameraCapture(
            module_host_table,
            VIDEO_OUTPUT_PORT,
            device_id.get() or None,
            max_width.get(),
            max_height.get(),
            output_pool_rotation_depth.get(),
            input_color_space.get(),
        )
        open_now.append(capture)
        _log_the_camera_opened(capture)
        try:
            capture.start()
        except BaseException:
            open_now.remove(capture)
            capture.close()
            raise
        return capture

    computed(open_the_camera)
