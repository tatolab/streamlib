# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A mask at the rate a model hands one on, with no model: a soft disc crossing the picture about
15 times a second of project time, slower than the project's beat on a real clock and on a stepped
one."""

from __future__ import annotations

import struct
from collections.abc import Callable
from typing import Annotated

from tatolab.sdk import (
    ColorInfo,
    Input,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

MASK_FORMAT = "rgba8_unorm"
#: The milliseconds between two masks: about 15 a second.
MASK_INTERVAL_MS = 66
#: A run of masks the output pool refused is logged at its first and then at every this many.
DROPPED_MASKS_BETWEEN_REPORTS = 900
#: How many masks the disc takes to cross the picture.
MASKS_IN_A_CROSSING = 60
_WORKGROUP_SIDE = 8

_SOFT_DISC_SLANG = """\
[[vk::binding(0, 0)]] [format("rgba8")] RWTexture2D<float4> mask;
struct Disc { float across; };
[[vk::push_constant]] ConstantBuffer<Disc> disc;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    uint width;
    uint height;
    mask.GetDimensions(width, height);
    if (invocation.x >= width || invocation.y >= height) { return; }
    float2 from_the_center = float2(invocation.xy) + 0.5 - float2(disc.across * width, 0.5 * height);
    float radius = 0.35 * height;
    float covered = 0.5 * (1.0 - smoothstep(0.8 * radius, radius, length(from_the_center)));
    mask[invocation.xy] = float4(covered, covered, covered, covered);
}
"""


class MasksDue:
    """Which runs of the node write a mask: one for each `MASK_INTERVAL_MS` of project time.

    A real clock runs the node at that interval, so every run is due; a stepped clock runs it at
    each step, however short. A run up to half an interval early is due, as the real clock's own
    runs come a little before or after their time."""

    def __init__(self) -> None:
        self._next_due_ns: "int | None" = None

    def is_due(self, time_ns: int) -> bool:
        """Whether the run at `time_ns` writes a mask, the next one due an interval after it."""
        interval_ns = MASK_INTERVAL_MS * 1_000_000
        if self._next_due_ns is None:
            self._next_due_ns = time_ns
        if time_ns < self._next_due_ns - interval_ns // 2:
            return False
        self._next_due_ns += interval_ns
        return True


def _workgroups_covering(pixels: int) -> int:
    return (pixels + _WORKGROUP_SIDE - 1) // _WORKGROUP_SIDE


@node.meta(description="Writes a soft disc crossing the picture, about 15 masks a second")
@node(execution="continuous", interval_ms=MASK_INTERVAL_MS)
def MaskAt15Hertz(
    *,
    ctx: RuntimeContextFullAccess,
    width: Input[int] = Input(1280),
    height: Input[int] = Input(720),
    mask: OutputPin[Annotated[Texture, TexturePixelFormats(MASK_FORMAT)]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Each mask is white at half coverage inside the disc, premultiplied, and clear outside it."""
    kernel = ctx.gpu_limited_access.create_compute_kernel(
        source=_SOFT_DISC_SLANG,
        push_constant_size=struct.calcsize("<f"),
        bindings={"mask": "storage_image"},
    )
    ring = NodeOutputTextureRing(MASK_FORMAT, ["storage_binding", "texture_binding"])
    masks_due = MasksDue()
    masks_written = 0
    consecutive_dropped_masks = 0

    def each_mask(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal masks_written, consecutive_dropped_masks
        time_ns = frame_ctx.time
        if not masks_due.is_due(time_ns):
            return
        mask_width, mask_height = width.get(), height.get()
        try:
            texture = ring.next_texture_for_this_frame(
                frame_ctx.gpu_limited_access, mask_width, mask_height
            )
        except RuntimeError as refusal:
            if consecutive_dropped_masks % DROPPED_MASKS_BETWEEN_REPORTS == 0:
                log.warn(f"MaskAt15Hertz: dropped mask {masks_written}: {refusal}")
            consecutive_dropped_masks += 1
            return
        consecutive_dropped_masks = 0
        kernel.dispatch(
            bindings={"mask": texture},
            group_count=(_workgroups_covering(mask_width), _workgroups_covering(mask_height), 1),
            push_constants=struct.pack(
                "<f", (masks_written % MASKS_IN_A_CROSSING) / MASKS_IN_A_CROSSING
            ),
        )
        masks_written += 1
        mask.write(TextureToWrite.of_texture(texture, ColorInfo()), timestamp_ns=time_ns)

    return each_mask
