# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A frame converted on the GPU to UYVY, the 8-bit 4:2:2 picture NDI carries, where the CPU reads it."""

from __future__ import annotations

from tatolab.sdk import (
    ColorInfo,
    ComputeKernel,
    GpuContextLimitedAccess,
    GpuSurfaceHandle,
    Texture,
)

_WORKGROUP_SIZE = 8

UYVY_KERNEL_SLANG = f"""\
[[vk::binding(0, 0)]] Sampler2D picture;
[[vk::binding(1, 0)]] [format("rgba8")] RWTexture2D<float4> uyvy_pairs;
// BT.709 at every extent: NDI 6.4's library turns UYVY into RGB by it from 640x360 to 3840x2160 and
// ignores the matrix the metadata names, though NDI's manual lists BT.601 for standard definition
// and BT.2020 above 1920x1080.
static const float RED_WEIGHT = 0.2126;
static const float BLUE_WEIGHT = 0.0722;

// A pixel as Y', Cb, Cr: luma from 0 to 1, each color difference from -0.5 to 0.5.
float3 luma_and_color_differences(int2 at) {{
    float3 color = saturate(picture.Load(int3(at, 0)).rgb);
    float luma = RED_WEIGHT * color.r + (1.0 - RED_WEIGHT - BLUE_WEIGHT) * color.g
        + BLUE_WEIGHT * color.b;
    return float3(
        luma,
        (color.b - luma) / (2.0 * (1.0 - BLUE_WEIGHT)),
        (color.r - luma) / (2.0 * (1.0 - RED_WEIGHT)));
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
    // BT.709 sites 4:2:2 chroma on the left pixel of each pair.
    float2 chroma = 0.25 * before.yz + 0.5 * first.yz + 0.25 * second.yz;
    float2 limited_luma = (16.0 + 219.0 * float2(first.x, second.x)) / 255.0;
    float2 limited_chroma = (128.0 + 224.0 * chroma) / 255.0;
    uyvy_pairs[invocation.xy] = float4(
        limited_chroma.x, limited_luma.x, limited_chroma.y, limited_luma.y);
}}
"""


HIGH_DYNAMIC_RANGE_TRANSFERS = ("smpte2084", "arib_std_b67")
HIGH_DYNAMIC_RANGE_SPACE_MARKS = ("Rec.2100", "ST2084", "HDR")
"""What the name of every high-dynamic-range display space holds one of, in OCIO's ACES configs."""

_NDI_PRIMARIES = {"bt2020": "bt_2020", "smpte170m": "bt_601", "bt470_bg": "bt_601"}


def is_high_dynamic_range(color: "ColorInfo | None") -> bool:
    """Whether a picture's transfer, or the color space it names instead of one, is PQ or HLG."""
    if color is None:
        return False
    return color.transfer in HIGH_DYNAMIC_RANGE_TRANSFERS or any(
        mark in (color.space or "") for mark in HIGH_DYNAMIC_RANGE_SPACE_MARKS
    )


def color_metadata_of(color: "ColorInfo | None") -> bytes:
    """The `ndi_color_info` element a receiver reads the picture's color from."""
    primaries = _NDI_PRIMARIES.get((color.primaries if color else None) or "", "bt_709")
    return (
        f'<ndi_color_info primaries="{primaries}" transfer="bt_709" matrix="bt_709" />'
    ).encode("ascii")


def _workgroups_covering(pixels: int) -> int:
    return (pixels + _WORKGROUP_SIZE - 1) // _WORKGROUP_SIZE


class UyvyPictures:
    """Two UYVY pictures of one extent, written in turn.

    NDI reads one while the GPU writes the other. Each texel is one pair of pixels, its bytes
    U, Y, V, Y. They are textures, not pixel buffers, because on Linux and Windows the CPU reads
    a locked texture through cached memory where the device has it, and a pixel buffer through
    uncached memory, which NDI reads too slowly for 60 pictures a second at 1920x1080.
    """

    def __init__(
        self, gpu_limited_access: GpuContextLimitedAccess, width: int, height: int
    ) -> None:
        self.width = width
        self.height = height
        self._pictures: "list[GpuSurfaceHandle]" = [
            gpu_limited_access.acquire_texture(
                width // 2,
                height,
                "rgba8_unorm",
                ["storage_binding", "copy_src"],
                stays_in_the_node=True,
            )
            for _ in range(2)
        ]
        self._next = 0
        self._being_read: "GpuSurfaceHandle | None" = None

    def convert(
        self,
        gpu_limited_access: GpuContextLimitedAccess,
        kernel: ComputeKernel,
        frame: Texture,
    ) -> GpuSurfaceHandle:
        """`frame` as UYVY in the picture nothing reads, locked for reading until
        `now_read` names the one after it."""
        picture = self._pictures[self._next]
        with gpu_limited_access.pass_list() as passes:
            passes.dispatch(
                kernel,
                {"picture": frame.surface_id, "uyvy_pairs": picture},
                (_workgroups_covering(self.width // 2), _workgroups_covering(self.height), 1),
                name="to_uyvy",
            )
        picture.lock(read_only=True)
        return picture

    def now_read(self, picture: GpuSurfaceHandle) -> None:
        """NDI reads `picture` and no longer the one before it."""
        no_longer_read = self._being_read
        self._being_read = picture
        self._next = 1 - self._next
        if no_longer_read is not None:
            no_longer_read.unlock()

    def close(self) -> None:
        """Release the pictures, once nothing reads them."""
        if self._being_read is not None:
            self._being_read.unlock()
            self._being_read = None
        for surface in self._pictures:
            surface.close()
