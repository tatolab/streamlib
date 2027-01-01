# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A picture effect of several steps: a blur so wide that one shader reading every pixel under it
would be slow, drawn as four quick ones.

The picture is shrunk to a quarter, blurred across, blurred down, then drawn back at its own size.
The steps are one frame program: declared once, then each frame names its picture and its settings,
and all of them run on the GPU together with the rest of the project's drawing.
"""

from __future__ import annotations

import struct
from typing import Annotated, Any, Callable

from tatolab.sdk import (
    Description,
    FrameProgramRefused,
    Input,
    InputPin,
    Label,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    PicturesNamedForOneImport,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    node,
)

PICTURE_FORMAT = "rgba8_unorm"
#: The steps between hold more than 8 bits, so a soft blur shows no bands.
STEP_FORMAT = "rgba16_float"
DRAWN_AND_SAMPLED = ["render_attachment", "texture_binding"]
#: Each step draws a picture halved this many times: a quarter as wide and as high.
STEP_SHIFT = 2

#: Each step covers its whole picture with one triangle, reaching past the picture's corners.
FULL_SCREEN_TRIANGLE_SLANG = """
float4 main(uint corner : SV_VulkanVertexID) : SV_Position
{
    float2 at = float2(float((corner << 1u) & 2u), float(corner & 2u));
    return float4(at * 2.0 - 1.0, 0.0, 1.0);
}
"""

#: Each shader reads the step before it as `before`, at `uv` from 0 to 1 across the picture.
STEP_SLANG = """
[[vk::binding(0, 0)]] Sampler2D before;

float2 size_of_before()
{
    uint width, height;
    before.GetDimensions(width, height);
    return float2(width, height);
}
"""

SHRINK_SLANG = f"""{STEP_SLANG}
float4 main(float4 position : SV_Position) : SV_Target0
{{
    float2 size = size_of_before();
    // The size drawn at, rounded down, so the last pixel ends at the picture's own edge.
    float2 shrunk_size = max(floor(size / {1 << STEP_SHIFT}.0), 1.0);
    float2 uv = position.xy / shrunk_size;
    // Each read averages the four pixels it falls between, so four cover sixteen.
    float4 sum = before.SampleLevel(uv + float2(-1.0, -1.0) / size, 0) + before.SampleLevel(uv + float2(1.0, -1.0) / size, 0)
        + before.SampleLevel(uv + float2(-1.0, 1.0) / size, 0) + before.SampleLevel(uv + float2(1.0, 1.0) / size, 0);
    return sum * 0.25;
}}
"""


def blur_slang(along: str) -> str:
    """A blur along one axis, `along` being the step between two pixels of it."""
    return f"""{STEP_SLANG}
struct Settings {{ float radius; }};
[[vk::push_constant]] ConstantBuffer<Settings> settings;

float4 main(float4 position : SV_Position) : SV_Target0
{{
    float2 size = size_of_before();
    float4 sum = float4(0.0);
    float weights = 0.0;
    for (int read = -12; read <= 12; read++)
    {{
        float place = float(read) / 12.0;
        float weight = exp(-4.5 * place * place);
        // The radius is of the picture's height either way, so the blur is round.
        sum += before.SampleLevel((position.xy + {along} * place * settings.radius * size.y) / size, 0) * weight;
        weights += weight;
    }}
    return sum / weights;
}}
"""


ENLARGE_SLANG = f"""{STEP_SLANG}
[[vk::binding(1, 0)]] Sampler2D picture;

float4 main(float4 position : SV_Position) : SV_Target0
{{
    uint width, height;
    picture.GetDimensions(width, height);
    return before.SampleLevel(position.xy / float2(width, height), 0);
}}
"""


@node.meta(category="Filters", description="Blur a picture so widely that only its colors are left.")
@node(execution="reactive")
def WideBlur(
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(PICTURE_FORMAT),
            StreamDelivery("newest"),
            Description("The picture to blur"),
            Label("Picture"),
        ]
    ],
    radius: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=0.5),
            Description("How far the blur reaches, as a part of the picture's height"),
            Label("Radius"),
        ]
    ] = Input(0.1),
    blurred: OutputPin[
        Annotated[Texture, TexturePixelFormats(PICTURE_FORMAT), Description("The blurred picture"), Label("Blurred")]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    def shader(name: str, fragment_source: str, target_format: str, push_constant_size: int = 0) -> Any:
        return ctx.gpu_full_access.create_graphics_kernel(
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=fragment_source,
            color_attachment_formats=[target_format],
            push_constant_size=push_constant_size,
            label=name,
        )

    shrink = shader("wide-blur-shrink", SHRINK_SLANG, STEP_FORMAT)
    blur_across = shader("wide-blur-across", blur_slang("float2(1.0, 0.0)"), STEP_FORMAT, 4)
    blur_down = shader("wide-blur-down", blur_slang("float2(0.0, 1.0)"), STEP_FORMAT, 4)
    enlarge = shader("wide-blur-enlarge", ENLARGE_SLANG, PICTURE_FORMAT)
    output_ring = NodeOutputTextureRing(PICTURE_FORMAT, DRAWN_AND_SAMPLED)
    # Which picture each frame read, as the GPU may still be drawing the newest one.
    pictures = PicturesNamedForOneImport()
    program: Any = None
    declared: "tuple[Any, Any] | None" = None

    def declare(width: int, height: int) -> "tuple[Any, Any]":
        """The four steps, by what a frame sets: its picture and the radius."""
        with program.declare(extent=(width, height)) as declaration:
            imported = declaration.imported("picture", "texture", PICTURE_FORMAT, ["texture_binding"])
            radius_bytes = declaration.per_frame_bytes("radius", bytes(4))

            def draw_a_step(name: str, kernel: Any, before: Any, settings: Any = None) -> Any:
                step = declaration.transient_of_the_extent(name, STEP_FORMAT, DRAWN_AND_SAMPLED, shift=STEP_SHIFT)
                declaration.draw(
                    kernel,
                    bindings={"before": before},
                    color_targets=[step],
                    extent=declaration.of_the_extent(STEP_SHIFT),
                    vertex_count=3,
                    push_constants=settings,
                    name=name,
                )
                return step

            shrunk = draw_a_step("shrunk", shrink, imported)
            across = draw_a_step("blurred across", blur_across, shrunk, radius_bytes)
            down = draw_a_step("blurred down", blur_down, across, radius_bytes)
            declaration.draw(
                enlarge,
                bindings={"before": down, "picture": imported},
                color_targets=[declaration.export_of_the_extent(output_ring)],
                extent=declaration.of_the_extent(),
                vertex_count=3,
                name="enlarged",
            )
        return imported, radius_bytes

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal program, declared
        newest = pictures.picture_to_name(picture.read())
        if newest is None:
            return
        if program is None:
            program = frame_ctx.gpu_limited_access.frame_program("wide-blur")
        if declared is None:
            declared = declare(newest.width, newest.height)
        imported, radius_bytes = declared
        try:
            with program.frame() as this_frame:
                this_frame.set_extent(newest.width, newest.height)
                pictures.name(this_frame, imported, newest)
                this_frame.set(radius_bytes, struct.pack("<f", radius.get()))
        except Exception as failure:
            pictures.the_frame_failed()
            if isinstance(failure, FrameProgramRefused):
                declared = None
            raise
        read = pictures.picture_read_by(this_frame, imported)
        if not read.is_read_again:
            blurred.write(
                TextureToWrite.of_texture(program.exported(output_ring), read.color), timestamp_ns=read.timestamp_ns
            )

    return each_frame
