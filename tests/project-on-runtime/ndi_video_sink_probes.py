# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The picture `test_ndi_video_sink.py` sends: every frame the same, each channel a ramp."""

from typing import Annotated, Callable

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

# An odd width, and a row of pairs no device's row alignment divides.
STANDARD_DEFINITION = (131, 66)
HIGH_DEFINITION = (1283, 722)

CHANNEL_RAMPS_SLANG = """\
[[vk::binding(0, 0)]] [format("rgba8")] RWTexture2D<float4> picture;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    uint width;
    uint height;
    picture.GetDimensions(width, height);
    if (invocation.x >= width || invocation.y >= height) { return; }
    uint3 ramps = uint3(invocation.x * 7, invocation.y * 3, invocation.x * 5 + invocation.y) % 256;
    picture[invocation.xy] = float4(float3(ramps) / 255.0, 1.0);
}
"""


@node(execution="continuous", interval_ms=40)
def ChannelRampsSource(
    *,
    width: Input[int] = Input(STANDARD_DEFINITION[0]),
    height: Input[int] = Input(STANDARD_DEFINITION[1]),
    video: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Publishes the ramps every 40 milliseconds."""
    kernel = ctx.gpu_limited_access.create_compute_kernel(
        source=CHANNEL_RAMPS_SLANG, bindings={"picture": "storage_image"}
    )
    ring = NodeOutputTextureRing("rgba8_unorm", ["storage_binding", "texture_binding"])

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        with frame_ctx.gpu_limited_access.pass_list() as passes:
            picture = passes.export(ring, width.get(), height.get())
            workgroups = (width.get() // 8 + 1, height.get() // 8 + 1, 1)
            passes.dispatch(kernel, {"picture": picture}, workgroups)
        video.write(
            TextureToWrite.of_texture(
                passes.exported(ring), ColorInfo(primaries="bt709", transfer="srgb")
            )
        )

    return each_frame
