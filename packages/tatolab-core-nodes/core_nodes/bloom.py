# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`Bloom`: light brighter than a threshold glows around itself, in any picture.

Bloom halves the picture's light down four times and adds each level back up the chain, blurring
each with a tent as it goes up, as Jimenez lays out ("Next Generation Post Processing in Call of
Duty: Advanced Warfare", 2014). Only the light brighter than the threshold goes down the chain,
its first level averaged by brightness so a single bright pixel does not shimmer. The top of the
chain is added, by the strength, to the picture's own light.

A 16-bit float picture holds light, as Scene Render's `scene_linear` does, and an 8-bit one is
sRGB: its light is worked out to bloom it, and the result encoded again, so a picture is handed on
in the format and color it came in. The passes are one frame program, declared once for the
formats that arrive: a frame names its picture, its mask, the strength and the threshold.
"""

from __future__ import annotations

import struct
from collections.abc import Callable
from dataclasses import dataclass
from typing import Annotated, Any

from tatolab.sdk import (
    Description,
    FinishOff,
    Input,
    InputPin,
    Label,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    node,
)
from tatolab.sdk.ocio_gpu import FULL_SCREEN_TRIANGLE_SLANG

from ._pictures_named_for_one_import import FrameProgramRefused, PictureRead, PicturesNamedForOneImport

__all__ = ["Bloom"]

#: The format of a picture that holds light, and of one in sRGB.
LIGHT_FORMAT, SRGB_FORMAT = "rgba16_float", "rgba8_unorm"
PICTURE_FORMATS = (LIGHT_FORMAT, SRGB_FORMAT)
MASK_FORMATS = ("r8_unorm", "rgba8_unorm")
#: The format the glow is held in on its way down and up the chain.
GLOW_FORMAT = "rgba16_float"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
_SAMPLED_USAGE = ["texture_binding"]
#: What the node reports the GPU's time on a frame's passes as.
BLOOM_TIMING = "bloom"

#: How many times bloom halves the picture.
BLOOM_LEVELS = 4
#: The brightest a 16-bit float holds, short of its largest: brighter light is drawn as this.
BRIGHTEST_LIGHT = 60000.0
#: The enable flag that runs the chain, off while the strength is 0.
GLOWS = "glows"

#: `float threshold; uint picture_is_srgb; uint has_a_mask;`.
_BRIGHT_LIGHT_SETTINGS = struct.Struct("<fII")
#: `float strength; uint picture_is_srgb;`.
_ADD_GLOW_SETTINGS = struct.Struct("<fI")

_LIGHT_OF_A_PICTURE_SLANG = """
float3 srgb_to_linear(float3 c) {
    return lerp(c / 12.92, pow((c + 0.055) / 1.055, 2.4), step(0.04045, c));
}

float3 linear_to_srgb(float3 c) {
    c = saturate(c);
    return lerp(c * 12.92, 1.055 * pow(c, 1.0 / 2.4) - 0.055, step(0.0031308, c));
}

// The light of a pixel read from the picture, premultiplied by its alpha as the pixel is.
float3 light_of(float4 pixel, bool picture_is_srgb) {
    if (!picture_is_srgb) return pixel.rgb;
    return pixel.a > 0.0 ? srgb_to_linear(saturate(pixel.rgb / pixel.a)) * pixel.a : float3(0.0, 0.0, 0.0);
}
"""


def bloom_down_slang(level: int) -> str:
    """A level of the chain going down: thirteen bilinear reads of the level above, weighted as
    Jimenez weighs them. The first level takes the light brighter than the threshold, less what
    the mask covers, each of its five blocks of reads averaged by brightness. Each level reads
    through a binding number of its own, so its kernel compiles apart from the others': the engine
    shares one kernel between identical shaders, and a batch draws a kernel once."""
    if level == 0:
        reads = f"""
{_LIGHT_OF_A_PICTURE_SLANG}
struct BrightLight {{
    float threshold;
    uint picture_is_srgb;
    uint has_a_mask;
}};
[[vk::push_constant]] ConstantBuffer<BrightLight> bright;

[[vk::binding(0, 0)]] Sampler2D above;
[[vk::binding(1, 0)]] Sampler2D mask;

float3 read(float2 uv) {{
    float3 light = max(light_of(above.SampleLevel(uv, 0), bright.picture_is_srgb != 0u), 0.0);
    float peak = max(light.r, max(light.g, light.b));
    light *= max(peak - bright.threshold, 0.0) / max(peak, 1e-4);
    if (bright.has_a_mask != 0u) light *= 1.0 - saturate(mask.SampleLevel(uv, 0).r);
    return light;
}}

float weight_of(float3 light) {{
    return 1.0 / (1.0 + max(light.r, max(light.g, light.b)));
}}
"""
    else:
        reads = f"""
[[vk::binding({level + 1}, 0)]] Sampler2D above;

float3 read(float2 uv) {{
    return above.SampleLevel(uv, 0).rgb;
}}

float weight_of(float3 light) {{
    return 1.0;
}}
"""
    return f"""{reads}
float3 block(float3 a, float3 b, float3 c, float3 d) {{
    float4 weights = float4(weight_of(a), weight_of(b), weight_of(c), weight_of(d));
    return (a * weights.x + b * weights.y + c * weights.z + d * weights.w) / dot(weights, float4(1.0));
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    uint width, height;
    above.GetDimensions(width, height);
    float2 texel = 1.0 / float2(float(width), float(height));
    float2 uv = position.xy / float2(float(max(width / 2u, 1u)), float(max(height / 2u, 1u)));
    float3 a = read(uv + texel * float2(-2.0, -2.0));
    float3 b = read(uv + texel * float2(0.0, -2.0));
    float3 c = read(uv + texel * float2(2.0, -2.0));
    float3 d = read(uv + texel * float2(-1.0, -1.0));
    float3 e = read(uv + texel * float2(1.0, -1.0));
    float3 f = read(uv + texel * float2(-2.0, 0.0));
    float3 g = read(uv);
    float3 h = read(uv + texel * float2(2.0, 0.0));
    float3 i = read(uv + texel * float2(-1.0, 1.0));
    float3 j = read(uv + texel * float2(1.0, 1.0));
    float3 k = read(uv + texel * float2(-2.0, 2.0));
    float3 l = read(uv + texel * float2(0.0, 2.0));
    float3 m = read(uv + texel * float2(2.0, 2.0));
    float3 sum = block(d, e, i, j) * 0.5 + block(a, b, f, g) * 0.125 + block(b, c, g, h) * 0.125
        + block(f, g, k, l) * 0.125 + block(g, h, l, m) * 0.125;
    return float4(sum, 1.0);
}}
"""


def bloom_up_slang(level: int) -> str:
    """A level of the chain going up: the level below, read through a 3x3 tent, added to this
    level as it went down, each level through binding numbers of its own as going down."""
    return f"""
[[vk::binding({2 * level}, 0)]] Sampler2D below;
[[vk::binding({2 * level + 1}, 0)]] Sampler2D here;

float4 main(float4 position : SV_Position) : SV_Target0 {{
    uint width, height;
    here.GetDimensions(width, height);
    uint below_width, below_height;
    below.GetDimensions(below_width, below_height);
    float2 uv = position.xy / float2(float(width), float(height));
    float2 texel = 1.0 / float2(float(below_width), float(below_height));
    float3 sum = float3(0.0, 0.0, 0.0);
    for (int y = -1; y <= 1; y++) {{
        for (int x = -1; x <= 1; x++) {{
            float weight = float((2 - abs(x)) * (2 - abs(y))) / 16.0;
            sum += below.SampleLevel(uv + texel * float2(float(x), float(y)), 0).rgb * weight;
        }}
    }}
    return float4(here.Load(int3(int2(position.xy), 0)).rgb + sum, 1.0);
}}
"""


#: Adds the top of the chain to the picture. A pixel no glow reaches is handed on as it came, and
#: over nothing a glow shows as much as it is bright.
ADD_GLOW_SLANG = f"""
{_LIGHT_OF_A_PICTURE_SLANG}
struct AddGlow {{
    float strength;
    uint picture_is_srgb;
}};
[[vk::push_constant]] ConstantBuffer<AddGlow> add;

[[vk::binding(0, 0)]] Sampler2D picture;
[[vk::binding(1, 0)]] Sampler2D glow;

float4 main(float4 position : SV_Position) : SV_Target0 {{
    float4 pixel = picture.Load(int3(int2(position.xy), 0));
    if (add.strength <= 0.0) return pixel;
    uint width, height;
    picture.GetDimensions(width, height);
    float2 uv = position.xy / float2(float(width), float(height));
    float3 added = max(glow.SampleLevel(uv, 0).rgb, 0.0) * add.strength;
    if (all(added <= 0.0)) return pixel;
    bool picture_is_srgb = add.picture_is_srgb != 0u;
    float3 light = min(light_of(pixel, picture_is_srgb) + added, {BRIGHTEST_LIGHT});
    float alpha = pixel.a > 0.0 ? pixel.a : saturate(max(light.r, max(light.g, light.b)));
    if (picture_is_srgb) light = linear_to_srgb(light / alpha) * alpha;
    return float4(light, alpha);
}}
"""


class _BloomKernels:
    """The kernels bloom draws with, whatever the picture: only the last one's target follows the
    picture's format."""

    def __init__(self, gpu: Any) -> None:
        def kernel(label: str, fragment: str, target_format: str, settings: "struct.Struct | None") -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=[target_format],
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=fragment,
                push_constant_size=settings.size if settings else 0,
                label=label,
            )

        # Only the first level reads settings, and a kernel whose shaders read no push constants
        # is refused some.
        self.down = [
            kernel(f"bloom-down-{level}", bloom_down_slang(level), GLOW_FORMAT, None if level else _BRIGHT_LIGHT_SETTINGS)
            for level in range(BLOOM_LEVELS)
        ]
        self.up = [
            kernel(f"bloom-up-{level}", bloom_up_slang(level), GLOW_FORMAT, None) for level in range(BLOOM_LEVELS - 1)
        ]
        self.add_glow_by_picture_format = {
            picture_format: kernel(f"bloom-add-glow-{picture_format}", ADD_GLOW_SLANG, picture_format, _ADD_GLOW_SETTINGS)
            for picture_format in PICTURE_FORMATS
        }


@dataclass(frozen=True)
class _BloomDeclared:
    """A declaration of the program, by what a frame sets of it."""

    #: The picture's format, and the mask's, `None` with no mask.
    formats: "tuple[str, str | None]"
    picture: Any
    mask: Any
    bright_light_settings: Any
    add_glow_settings: Any
    output_ring: NodeOutputTextureRing


class _BloomProgram:
    """The frame program that blooms each picture. A picture or a mask of another format declares
    it again; another size, strength or threshold does not."""

    def __init__(self, kernels: _BloomKernels) -> None:
        self._kernels = kernels
        self._program: Any = None
        self._declared: "_BloomDeclared | None" = None
        self._output_ring_by_format = {
            picture_format: NodeOutputTextureRing(picture_format, _DRAWN_AND_SAMPLED_USAGE)
            for picture_format in PICTURE_FORMATS
        }
        self.pictures = PicturesNamedForOneImport()

    def bloom(
        self,
        frame_ctx: RuntimeContextLimitedAccess,
        picture: Texture,
        mask: "Texture | None",
        strength: float,
        threshold: float,
    ) -> "tuple[Any, PictureRead] | None":
        """Bloom `picture`, and answer the texture drawn into and the picture it was drawn from. A
        `picture` of a node on another rate that the GPU still writes is not waited for: the one
        before it is drawn, answered as `None` where it was drawn before, and `pictures` has
        `picture` named again."""
        if self._program is None:
            self._program = frame_ctx.gpu_limited_access.frame_program("bloom")
        formats = (picture.format, None if mask is None else mask.format)
        declared = self._declared
        if declared is None or declared.formats != formats:
            self._declared = None
            declared = self._declared = self._declare(formats, (picture.width, picture.height))
        picture_is_srgb = int(picture.format == SRGB_FORMAT)
        try:
            with self._program.frame() as this_frame:
                this_frame.set_extent(picture.width, picture.height)
                self.pictures.name(this_frame, declared.picture, picture)
                if mask is not None:
                    this_frame.import_frame(declared.mask, mask.surface_id)
                this_frame.enable(GLOWS, strength > 0.0)
                this_frame.set(
                    declared.bright_light_settings,
                    _BRIGHT_LIGHT_SETTINGS.pack(threshold, picture_is_srgb, int(mask is not None)),
                )
                this_frame.set(
                    declared.add_glow_settings, _ADD_GLOW_SETTINGS.pack(strength / BLOOM_LEVELS, picture_is_srgb)
                )
        except Exception as failure:
            self.pictures.the_frame_failed()
            if isinstance(failure, FrameProgramRefused):
                # A program the engine invalidated is refused every frame until it is declared again.
                self._declared = None
            raise
        for completed in this_frame.gpu_times_of_completed_ticks:
            frame_ctx.report_timing(
                BLOOM_TIMING, sum(milliseconds for _, milliseconds in completed.gpu_time_of_each_pass)
            )
        read = self.pictures.picture_read_by(this_frame, declared.picture)
        return None if read.is_read_again else (self._program.exported(declared.output_ring), read)

    def _declare(self, formats: "tuple[str, str | None]", extent: "tuple[int, int]") -> _BloomDeclared:
        picture_format, mask_format = formats
        output_ring = self._output_ring_by_format[picture_format]
        with self._program.declare(extent=extent) as declaration:
            picture = declaration.imported("picture", "texture", picture_format, _SAMPLED_USAGE)
            # With no mask the first level binds the picture in its place, and never reads it.
            mask = (
                picture if mask_format is None else declaration.imported("mask", "texture", mask_format, _SAMPLED_USAGE)
            )
            bright_light_settings = declaration.per_frame_bytes(
                "bright light settings", bytes(_BRIGHT_LIGHT_SETTINGS.size)
            )
            add_glow_settings = declaration.per_frame_bytes("add glow settings", bytes(_ADD_GLOW_SETTINGS.size))

            def level_held(name: str, level: int) -> Any:
                return declaration.transient_of_the_extent(name, GLOW_FORMAT, _DRAWN_AND_SAMPLED_USAGE, shift=level + 1)

            def draw_a_level(kernel: Any, bindings: "dict[str, Any]", target: Any, level: int, settings: Any) -> None:
                declaration.draw(
                    kernel,
                    bindings=bindings,
                    color_targets=[target],
                    extent=declaration.of_the_extent(level + 1),
                    vertex_count=3,
                    push_constants=settings,
                    name="bloom",
                    enabled_by=GLOWS,
                )

            down = [level_held(f"down {level}", level) for level in range(BLOOM_LEVELS)]
            draw_a_level(self._kernels.down[0], {"above": picture, "mask": mask}, down[0], 0, bright_light_settings)
            for level in range(1, BLOOM_LEVELS):
                draw_a_level(self._kernels.down[level], {"above": down[level - 1]}, down[level], level, None)
            glow = down[-1]
            for level in reversed(range(BLOOM_LEVELS - 1)):
                raised = level_held(f"up {level}", level)
                draw_a_level(self._kernels.up[level], {"below": glow, "here": down[level]}, raised, level, None)
                glow = raised
            declaration.draw(
                self._kernels.add_glow_by_picture_format[picture_format],
                bindings={"picture": picture, "glow": glow},
                color_targets=[declaration.export_of_the_extent(output_ring)],
                extent=declaration.of_the_extent(),
                vertex_count=3,
                push_constants=add_glow_settings,
                name="bloom",
            )
        return _BloomDeclared(formats, picture, mask, bright_light_settings, add_glow_settings, output_ring)


@node.meta(
    category="Filters",
    description=(
        "Make bright light glow around itself, in any picture: a renderer's, a camera's or an AI "
        "node's. Light brighter than `threshold` spreads softly over what is around it, by "
        "`strength`.\n\n"
        "The picture is handed on in the format and color it came in. A 16-bit float one is read "
        "as light, as Scene Render's `scene_linear` is, where 1 is white and light sources are "
        "brighter: put this node before the Output transform. An 8-bit one is read as sRGB and is "
        "never brighter than 1, so it glows only with a `threshold` under 1.\n\n"
        "What `mask` covers in white does not glow: link Scene Render's `video_mask` to keep a "
        "presenter's video as it was shot, while the set's glow still falls over it."
    ),
)
@node(execution="reactive")
def Bloom[Picture: Texture](
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[
        Annotated[Picture, StreamDelivery("newest"), Description("The picture whose bright light glows"), Label("Picture")]
    ],
    mask: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(*MASK_FORMATS),
            StreamDelivery("newest"),
            Description("Where the picture's light does not glow: white covers it, black leaves it"),
            Label("Mask"),
        ]
    ],
    strength: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            FinishOff(0.0),
            Description("How strongly bright light glows; 0 leaves the picture as it is"),
            Label("Strength"),
        ]
    ] = Input(0.1),
    threshold: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description("How bright light must be to glow, 1 being white"),
            Label("Threshold"),
        ]
    ] = Input(0.8),
    bloomed: OutputPin[
        Annotated[Picture, Description("The picture with its glow, in the format and color it came in"), Label("Bloomed")]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on each frame of `picture` with its light brighter than `threshold` glowing, less
    what the newest `mask` covers."""
    program = _BloomProgram(_BloomKernels(ctx.gpu_full_access))
    newest_mask: "Texture | None" = None

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest_mask
        arrived_mask = mask.read()
        if arrived_mask is not None:
            newest_mask = arrived_mask
        frame = program.pictures.picture_to_name(picture.read())
        if frame is None:
            return
        if frame.format not in PICTURE_FORMATS:
            raise ValueError(
                f"Bloom takes a picture in {' or '.join(PICTURE_FORMATS)}, and `picture` brought one in "
                f"{frame.format}. To fix: change it to one of them before it, as a Color transform does."
            )
        try:
            bloomed_picture = program.bloom(
                frame_ctx, frame, newest_mask, max(strength.get(), 0.0), max(threshold.get(), 0.0)
            )
        except Exception:
            # The frame may have been refused for its mask, which every frame after would name.
            newest_mask = None
            raise
        if bloomed_picture is None:
            return
        texture, drawn_from = bloomed_picture
        bloomed.write(TextureToWrite.of_texture(texture, drawn_from.color), timestamp_ns=drawn_from.timestamp_ns)

    return each_frame
