# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A mask at the rate a model hands one on, with no model: a soft disc crossing the picture about
15 times a second, slower than the project's beat."""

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
    node,
)

MASK_FORMAT = "rgba8_unorm"
#: The milliseconds between two masks: about 15 a second.
MASK_INTERVAL_MS = 66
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
    masks_written = 0

    def each_mask(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal masks_written
        mask_width, mask_height = width.get(), height.get()
        texture = ring.next_texture_for_this_frame(
            frame_ctx.gpu_limited_access, mask_width, mask_height
        )
        kernel.dispatch(
            bindings={"mask": texture},
            group_count=(_workgroups_covering(mask_width), _workgroups_covering(mask_height), 1),
            push_constants=struct.pack(
                "<f", (masks_written % MASKS_IN_A_CROSSING) / MASKS_IN_A_CROSSING
            ),
        )
        masks_written += 1
        mask.write(TextureToWrite.of_texture(texture, ColorInfo()), timestamp_ns=frame_ctx.time)

    return each_mask
