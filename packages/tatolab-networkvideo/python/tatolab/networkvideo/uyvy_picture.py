# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A frame converted on the GPU to UYVY, the 8-bit 4:2:2 picture NDI carries, where the CPU reads it."""

from __future__ import annotations

import struct
from dataclasses import dataclass

from tatolab.sdk import (
    ColorInfo,
    ComputeKernel,
    GpuContextLimitedAccess,
    GpuSurfaceHandle,
    Texture,
)

_WORKGROUP_SIZE = 8

_LUMA_WEIGHTS = struct.Struct("<ff")
LUMA_WEIGHTS_BYTE_COUNT = _LUMA_WEIGHTS.size

UYVY_KERNEL_SLANG = f"""\
[[vk::binding(0, 0)]] Sampler2D picture;
[[vk::binding(1, 0)]] [format("rgba8")] RWTexture2D<float4> uyvy_pairs;
struct LumaWeights {{ float red; float blue; }};
[[vk::push_constant]] ConstantBuffer<LumaWeights> weights;

// A pixel as Y', Cb, Cr: luma from 0 to 1, each color difference from -0.5 to 0.5.
float3 luma_and_color_differences(int2 at) {{
    float3 color = saturate(picture.Load(int3(at, 0)).rgb);
    float luma = weights.red * color.r + (1.0 - weights.red - weights.blue) * color.g
        + weights.blue * color.b;
    return float3(
        luma,
        (color.b - luma) / (2.0 * (1.0 - weights.blue)),
        (color.r - luma) / (2.0 * (1.0 - weights.red)));
}}

[numthreads({_WORKGROUP_SIZE}, {_WORKGROUP_SIZE}, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    uint pairs_across;
    uint rows;
    uyvy_pairs.GetDimensions(pairs_across, rows);
    if (invocation.x >= pairs_across || invocation.y >= rows) {{ return; }}
    int2 left = int2(int(invocation.x) * 2, int(invocation.y));
    float3 before = luma_and_color_differences(int2(max(left.x - 1, 0), left.y));
    float3 first = luma_and_color_differences(left);
    float3 second = luma_and_color_differences(left + int2(1, 0));
    // BT.601 and BT.709 site 4:2:2 chroma on the left pixel of each pair.
    float2 chroma = 0.25 * before.yz + 0.5 * first.yz + 0.25 * second.yz;
    float2 limited_luma = (16.0 + 219.0 * float2(first.x, second.x)) / 255.0;
    float2 limited_chroma = (128.0 + 224.0 * chroma) / 255.0;
    uyvy_pairs[invocation.xy] = float4(
        limited_chroma.x, limited_luma.x, limited_chroma.y, limited_luma.y);
}}
"""


@dataclass(frozen=True)
class NdiPictureColor:
    """How a picture's luma is weighed, and the name NDI has for that matrix."""

    ndi_matrix: str
    red_weight: float
    blue_weight: float


BT_601 = NdiPictureColor("bt_601", 0.299, 0.114)
BT_709 = NdiPictureColor("bt_709", 0.2126, 0.0722)

HIGH_DYNAMIC_RANGE_TRANSFERS = ("smpte2084", "arib_std_b67")

_NDI_PRIMARIES = {"bt2020": "bt_2020", "smpte170m": "bt_601", "bt470_bg": "bt_601"}


def ndi_picture_color_of(width: int, height: int) -> NdiPictureColor:
    """BT.601 for a picture of standard definition and BT.709 for a larger one."""
    return BT_709 if width > 720 or height > 576 else BT_601


def color_metadata_of(color: "ColorInfo | None", picture_color: NdiPictureColor) -> bytes:
    """The `ndi_color_info` element a receiver reads the picture's color from."""
    primaries = _NDI_PRIMARIES.get((color.primaries if color else None) or "", "bt_709")
    return (
        f'<ndi_color_info primaries="{primaries}" transfer="bt_709" '
        f'matrix="{picture_color.ndi_matrix}" />'
    ).encode("ascii")


def _workgroups_covering(pixels: int) -> int:
    return (pixels + _WORKGROUP_SIZE - 1) // _WORKGROUP_SIZE


class UyvyPictures:
    """Two host-visible UYVY pictures of one extent, written in turn.

    NDI reads one while the GPU writes the other. Each texel of the texture the kernel writes is
    one pair of pixels, its bytes U, Y, V, Y.
    """

    def __init__(
        self, gpu_limited_access: GpuContextLimitedAccess, width: int, height: int
    ) -> None:
        self.width = width
        self.height = height
        self._pairs: GpuSurfaceHandle = gpu_limited_access.acquire_texture(
            width // 2,
            height,
            "rgba8_unorm",
            ["storage_binding", "copy_src"],
            stays_in_the_node=True,
        )
        self._buffers = [
            gpu_limited_access.acquire_pixel_buffer(width // 2, height, "rgba") for _ in range(2)
        ]
        self._next = 0
        self._being_read: "GpuSurfaceHandle | None" = None

    def convert(
        self,
        gpu_limited_access: GpuContextLimitedAccess,
        kernel: ComputeKernel,
        frame: Texture,
        picture_color: NdiPictureColor,
    ) -> GpuSurfaceHandle:
        """`frame` as UYVY in the buffer nothing reads, locked for reading until
        `now_read` names the one after it."""
        buffer = self._buffers[self._next]
        with gpu_limited_access.pass_list() as passes:
            passes.dispatch(
                kernel,
                {"picture": frame.surface_id, "uyvy_pairs": self._pairs},
                (_workgroups_covering(self.width // 2), _workgroups_covering(self.height), 1),
                push_constants=_LUMA_WEIGHTS.pack(
                    picture_color.red_weight, picture_color.blue_weight
                ),
                name="to_uyvy",
            )
            passes.copy(self._pairs, buffer, name="to_the_cpu")
        buffer.lock(read_only=True)
        return buffer

    def now_read(self, buffer: GpuSurfaceHandle) -> None:
        """NDI reads `buffer` and no longer the one before it."""
        no_longer_read = self._being_read
        self._being_read = buffer
        self._next = 1 - self._next
        if no_longer_read is not None:
            no_longer_read.unlock()

    def close(self) -> None:
        """Release the pictures, once nothing reads them."""
        if self._being_read is not None:
            self._being_read.unlock()
            self._being_read = None
        for surface in (*self._buffers, self._pairs):
            surface.close()
