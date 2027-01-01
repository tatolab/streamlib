# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`NdiVideoSink`: video frames in, a named NDI® source on the local network out.

Each frame is converted to UYVY on the GPU and handed to the NDI library installed on this
machine, which compresses and sends it. While nobody receives the source, no frame is converted.

NDI® is a registered trademark of Vizrt NDI AB. https://ndi.video
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import Annotated

from tatolab.sdk import (
    ComputeKernel,
    Description,
    GpuContextLimitedAccess,
    Input,
    InputPin,
    PinControl,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    computed,
    log,
    node,
    performance,
)

from .declared_frame_rate import DeclaredFrameRate
from .ndi_runtime_library import open_ndi_library
from .ndi_sender import NdiSender
from .uyvy_picture import (
    HIGH_DYNAMIC_RANGE_TRANSFERS,
    LUMA_WEIGHTS_BYTE_COUNT,
    UYVY_KERNEL_SLANG,
    UyvyPictures,
    color_metadata_of,
    ndi_picture_color_of,
)

__all__ = ["NdiVideoSink"]

PICTURES_SENT = "pictures sent"
PICTURES_NOBODY_WATCHED = "pictures nobody watched"
RECEIVERS = "receivers"


def source_name_for(configured_name: "str | None", project_directory: str, node_name: str) -> str:
    """The configured name, or one naming Tato Studio, the project's folder and the node."""
    return (configured_name or "").strip() or " ".join(
        part for part in ("Tato Studio", Path(project_directory).name, node_name) if part
    )


class NdiVideoSending:
    """One source on the network and the pictures sent to it, from its creation to its close."""

    def __init__(self, source_name: str) -> None:
        self._sender = NdiSender(open_ndi_library(), source_name)
        self._frame_rate = DeclaredFrameRate()
        self._pictures: "UyvyPictures | None" = None
        self._sent = 0
        self._nobody_watched = 0
        performance.report_value(PICTURES_SENT, 0)
        performance.report_value(PICTURES_NOBODY_WATCHED, 0)
        log.info("NdiVideoSink: source created", source=self._sender.name_on_the_network)

    def send(
        self, gpu_limited_access: GpuContextLimitedAccess, kernel: ComputeKernel, frame: Texture
    ) -> None:
        """Send `frame` to whoever receives the source; with no receiver, convert nothing."""
        if frame.color is not None and frame.color.transfer in HIGH_DYNAMIC_RANGE_TRANSFERS:
            raise ValueError(
                "NdiVideoSink sends standard dynamic range only, and this picture is high "
                "dynamic range: put an Output Transform before it"
            )
        width = frame.width - frame.width % 2
        if width == 0:
            raise ValueError("NdiVideoSink sends pictures at least two pixels wide")
        frame_rate = self._frame_rate.after_a_frame_stamped(frame.timestamp_ns)
        receivers = self._sender.receiver_count()
        performance.report_value(RECEIVERS, receivers)
        if receivers == 0:
            self._nobody_watched += 1
            performance.report_value(PICTURES_NOBODY_WATCHED, self._nobody_watched)
            return
        pictures = self._pictures_of(gpu_limited_access, width, frame.height)
        picture_color = ndi_picture_color_of(width, frame.height)
        rows = pictures.convert(gpu_limited_access, kernel, frame, picture_color)
        rows_address = rows.base_address
        if rows_address is None:
            rows.unlock()
            raise RuntimeError("NdiVideoSink: the converted picture opened no host mapping")
        self._sender.send_uyvy_picture(
            rows_address=rows_address,
            bytes_per_row=rows.bytes_per_row,
            width=width,
            height=frame.height,
            frame_rate=frame_rate,
            metadata=color_metadata_of(frame.color, picture_color),
        )
        pictures.now_read(rows)
        self._sent += 1
        performance.report_value(PICTURES_SENT, self._sent)

    def _pictures_of(
        self, gpu_limited_access: GpuContextLimitedAccess, width: int, height: int
    ) -> UyvyPictures:
        held = self._pictures
        if held is not None:
            if (held.width, held.height) == (width, height):
                return held
            self._sender.wait_until_nothing_is_read()
            self._pictures = None
            held.close()
        self._pictures = UyvyPictures(gpu_limited_access, width, height)
        return self._pictures

    def close(self) -> None:
        """Take the source off the network, then release the pictures it read."""
        self._sender.close()
        if self._pictures is not None:
            self._pictures.close()
            self._pictures = None


@node.meta(
    description=(
        "Sends video frames to other machines on the local network as an NDI® source, which OBS, "
        "vMix and TouchDesigner list by name. Needs the NDI runtime from https://ndi.video. "
        "NDI® is a registered trademark of Vizrt NDI AB"
    ),
)
@node(scheduling="high")
def NdiVideoSink(
    *,
    name: Input[
        Annotated[
            str | None,
            Description(
                "The source's name, which receivers list after this machine's. Unset: `Tato "
                "Studio`, the project's folder and this node's name."
            ),
        ]
    ] = Input(None),
    video: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats("rgba8_unorm", "bgra8_unorm"),
            StreamDelivery("newest"),
            PinControl("preview"),
            Description("Video frames to send; a picture of odd width loses its last column"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Each frame's picture, sent to every receiver of one named source.

    The source is a computed value: a change of name creates the new source while the project
    plays, and the old one leaves the network at the next frame. Where NDI is not installed the node shows the device as
    missing, and it starts by itself once it is.
    """
    project_directory = ctx.project_directory
    node_name = ctx.node_name or ""
    kernel_gpu = ctx.gpu_limited_access
    source_name = computed(lambda: source_name_for(name.get(), project_directory, node_name))
    sending = computed(lambda: NdiVideoSending(source_name.get()))
    kernel = computed(
        lambda: kernel_gpu.create_compute_kernel(
            source=UYVY_KERNEL_SLANG,
            push_constant_size=LUMA_WEIGHTS_BYTE_COUNT,
            bindings={"picture": "sampled_texture", "uyvy_pairs": "storage_image"},
        )
    )

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is not None:
            sending.get().send(frame_ctx.gpu_limited_access, kernel.get(), frame)

    return each_frame
