# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`MotionBlur`: what moves in a picture blurs along its motion, as a film camera's shutter blurs it.

Each pixel is gathered along the fastest motion near it, as McGuire et al. lay out ("A
Reconstruction Filter for Plausible Motion Blur", 2012), with the weights Jimenez gives ("Next
Generation Post Processing in Call of Duty: Advanced Warfare", 2014): what is in front and moves
smears over what is behind, and where a blurred edge uncovers what is behind it, the picture beside
it stands in. The fastest motion near a pixel is found a tile at a time, from the tile it is in and
those around it.

The blur is worked out in light, so a bright spot leaves a bright streak: a 16-bit float picture
holds light already, and an 8-bit one is taken from sRGB and back. A pixel nothing moves near is
handed on as it came.

A picture is drawn with its own motion, depth and mask, by the time each is stamped with, so one
whose motion is late waits for it.
"""

from __future__ import annotations

import struct
from collections.abc import Callable
from typing import Annotated, Any, NamedTuple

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

from ._light_of_a_picture import BRIGHTEST_LIGHT, LIGHT_OF_A_PICTURE_SLANG, PICTURE_FORMATS, SRGB_FORMAT
from ._pictures_named_for_one_import import FrameProgramRefused
from ._pictures_of_one_frame import PicturesOfOneFrame

__all__ = ["MotionBlur"]

MOTION_FORMAT = "rg16_float"
DEPTH_FORMAT = "r32_float"
MASK_FORMATS = ("r8_unorm", "rgba8_unorm")
#: What each pixel moved while the shutter was open, and how near it is.
MOVING_FORMAT = "rgba16_float"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
_SAMPLED_USAGE = ["texture_binding"]
#: What the node reports the GPU's time on a frame's passes as.
MOTION_BLUR_TIMING = "motion blur"

#: A tile's side is 2 to this power pixels, which is also as far as a pixel smears each way: in a
#: picture up to `TALLEST_WITH_SMALL_TILES` rows tall, and in a taller one.
SMALL_TILE_SHIFT, LARGE_TILE_SHIFT = 5, 6
TALLEST_WITH_SMALL_TILES = 1440
#: The first pass over the motion takes the fastest of blocks 2 to this power pixels a side.
BLOCK_SHIFT = 2
#: How many samples are taken each way along the motion.
SAMPLES_EACH_WAY = 8
#: How sharply what is nearer is told from what is farther: by 1 over this share of the nearness,
#: one is wholly in front.
FRONT_WITHIN = 40.0

#: `float2 shutter_share; float longest; uint has_depth; uint has_a_mask;`.
_MOVING_SETTINGS = struct.Struct("<2ffII")
#: `uint picture_is_srgb; uint blurs; uint tile_shift;`.
_GATHER_SETTINGS = struct.Struct("<3I")

#: Each pixel's motion while the shutter was open, half of it each way from where it is drawn, in
#: the picture's pixels, none for what the mask covers; and how near it is, 1 the nearest.
MOVING_SLANG = """
struct Moving {
    float2 shutter_share;
    float longest;
    uint has_depth;
    uint has_a_mask;
};
[[vk::push_constant]] ConstantBuffer<Moving> moving;

[[vk::binding(0, 0)]] Sampler2D picture;
[[vk::binding(1, 0)]] Sampler2D motion;
[[vk::binding(2, 0)]] Sampler2D depth;
[[vk::binding(3, 0)]] Sampler2D mask;

// The texel of `texture` at `uv`, whatever its size.
float4 texel_at(Sampler2D texture, float2 uv) {
    uint width, height;
    texture.GetDimensions(width, height);
    return texture.Load(int3(int2(uv * float2(float(width), float(height))), 0));
}

float4 main(float4 position : SV_Position) : SV_Target0 {
    uint width, height;
    picture.GetDimensions(width, height);
    float2 uv = position.xy / float2(float(width), float(height));
    float2 half_smear = texel_at(motion, uv).xy * moving.shutter_share;
    if (moving.has_a_mask != 0u) half_smear *= 1.0 - saturate(texel_at(mask, uv).r);
    float length_of_it = length(half_smear);
    // Not a number is no motion.
    if (!(length_of_it > 0.0)) return float4(0.0, 0.0, moving.has_depth != 0u ? texel_at(depth, uv).r : 0.0, 1.0);
    half_smear *= min(1.0, moving.longest / length_of_it);
    // With no depth, what moves faster is taken to be in front.
    float nearness = moving.has_depth != 0u ? texel_at(depth, uv).r : min(length_of_it / moving.longest, 1.0);
    return float4(half_smear, nearness, 1.0);
}
"""


def fastest_of_a_block_slang(shift: int, binding: int) -> str:
    """The fastest motion of each block of `source`, 2 to the power `shift` texels a side, the last
    block along each side taking the texels left over. Read through `binding`, so the kernels of two
    of these passes compile apart: the engine shares one between identical shaders."""
    return f"""
[[vk::binding({binding}, 0)]] Sampler2D source;

float2 main(float4 position : SV_Position) : SV_Target0 {{
    uint width, height;
    source.GetDimensions(width, height);
    int2 size = int2(int(width), int(height));
    int2 blocks = max(size >> {shift}, int2(1, 1));
    int2 block = int2(position.xy);
    int2 first = block << {shift};
    int2 end = int2(block.x == blocks.x - 1 ? size.x : first.x + {1 << shift},
                    block.y == blocks.y - 1 ? size.y : first.y + {1 << shift});
    float2 fastest = float2(0.0, 0.0);
    float fastest_squared = 0.0;
    for (int y = first.y; y < end.y; y++) {{
        for (int x = first.x; x < end.x; x++) {{
            float2 here = source.Load(int3(x, y, 0)).xy;
            float squared = dot(here, here);
            if (squared > fastest_squared) {{
                fastest = here;
                fastest_squared = squared;
            }}
        }}
    }}
    return fastest;
}}
"""


#: The fastest motion of a tile and the eight around it.
FASTEST_AROUND_SLANG = """
[[vk::binding(0, 0)]] Sampler2D tiles;

float2 main(float4 position : SV_Position) : SV_Target0 {
    uint width, height;
    tiles.GetDimensions(width, height);
    int2 last = int2(int(width), int(height)) - 1;
    float2 fastest = float2(0.0, 0.0);
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            float2 there = tiles.Load(int3(clamp(int2(position.xy) + int2(x, y), int2(0, 0), last), 0)).xy;
            if (dot(there, there) > dot(fastest, fastest)) fastest = there;
        }
    }
    return fastest;
}
"""

#: The picture gathered along the fastest motion near each pixel.
GATHER_SLANG = f"""
{LIGHT_OF_A_PICTURE_SLANG}
struct Gather {{
    uint picture_is_srgb;
    uint blurs;
    uint tile_shift;
}};
[[vk::push_constant]] ConstantBuffer<Gather> gather;

[[vk::binding(0, 0)]] Sampler2D picture;
[[vk::binding(1, 0)]] Sampler2D moving;
[[vk::binding(2, 0)]] Sampler2D fastest_around;

static const int SAMPLES_EACH_WAY = {SAMPLES_EACH_WAY};

float4 light_at(int2 pixel) {{
    float4 read = picture.Load(int3(pixel, 0));
    return float4(light_of(read, gather.picture_is_srgb != 0u), read.a);
}}

// How much of `there` lies in front of `here`, and how much of `here` in front of `there`, by how
// near each is: half and half where they are as near.
float2 in_front(float there, float here) {{
    float apart = {FRONT_WITHIN} * (there - here) / max(max(there, here), 1e-6);
    return saturate(0.5 + float2(apart, -apart));
}}

// The weight of a sample `distance` pixels away: it smears here where it is in front and reaches
// this far, and shows through here where it is behind and this pixel smears as far.
float weight_of(float3 sample_moving, float3 here_moving, float distance) {{
    float2 front = in_front(sample_moving.z, here_moving.z);
    float2 reaches = saturate(float2(length(sample_moving.xy), length(here_moving.xy)) - distance + 1.0);
    return dot(front, reaches);
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    float4 as_it_came = picture.Load(int3(pixel, 0));
    if (gather.blurs == 0u) return as_it_came;
    uint width, height;
    picture.GetDimensions(width, height);
    int2 last = int2(int(width), int(height)) - 1;
    uint tiles_across, tiles_down;
    fastest_around.GetDimensions(tiles_across, tiles_down);
    int2 last_tile = int2(int(tiles_across), int(tiles_down)) - 1;
    // A different start for each pixel, by interleaved gradient noise, so few samples show as fine
    // grain and not as ghosts; it also moves where tiles meet, so no tile's edge shows.
    float noise = frac(52.9829189 * frac(dot(float2(pixel), float2(0.06711056, 0.00583715))));
    float other = frac(52.9829189 * frac(dot(float2(pixel.yx) + 17.0, float2(0.06711056, 0.00583715))));
    float tile_side = float(1u << gather.tile_shift);
    float2 moved = (float2(noise, other) - 0.5) * tile_side * 0.5;
    int2 tile = clamp(int2(floor((position.xy + moved) / tile_side)), int2(0, 0), last_tile);
    float2 along = fastest_around.Load(int3(tile, 0)).xy;
    float reach = length(along);
    if (reach < 0.5) return as_it_came;

    float3 here_moving = moving.Load(int3(pixel, 0)).xyz;
    float4 here = light_at(pixel);
    float4 gathered = float4(0.0, 0.0, 0.0, 0.0);
    float weights = 0.0;
    for (int index = 0; index < SAMPLES_EACH_WAY; index++) {{
        float share = (float(index) + 0.5 + (noise - 0.5)) / float(SAMPLES_EACH_WAY);
        float2 offset = along * share;
        int2 ahead = clamp(int2(floor(position.xy + offset)), int2(0, 0), last);
        int2 behind = clamp(int2(floor(position.xy - offset)), int2(0, 0), last);
        float3 ahead_moving = moving.Load(int3(ahead, 0)).xyz;
        float3 behind_moving = moving.Load(int3(behind, 0)).xyz;
        float distance = reach * share;
        float ahead_weight = weight_of(ahead_moving, here_moving, distance);
        float behind_weight = weight_of(behind_moving, here_moving, distance);
        // Behind a blurred edge there is no picture of what it uncovers: the sample on the other
        // side, of what is behind, stands in for the one on the edge's own.
        bool2 mirrored = bool2(ahead_moving.z > behind_moving.z,
                               length(behind_moving.xy) > length(ahead_moving.xy));
        ahead_weight = all(mirrored) ? behind_weight : ahead_weight;
        behind_weight = any(mirrored) ? behind_weight : ahead_weight;
        gathered += light_at(ahead) * ahead_weight + light_at(behind) * behind_weight;
        weights += ahead_weight + behind_weight;
    }}
    float samples = 2.0 * float(SAMPLES_EACH_WAY);
    if (weights <= 0.0) return as_it_came;
    // Where the samples cover only part of the time the shutter was open, the pixel's own light
    // was there for the rest of it.
    float4 blurred = (gathered + max(samples - weights, 0.0) * here) / max(weights, samples);
    float3 light = min(blurred.rgb, {BRIGHTEST_LIGHT});
    if (gather.picture_is_srgb != 0u) {{
        light = blurred.a > 0.0 ? linear_to_srgb(light / blurred.a) * blurred.a : float3(0.0, 0.0, 0.0);
    }}
    return float4(light, blurred.a);
}}
"""


class _MotionBlurKernels:
    """The kernels the blur draws with: only the last one's target follows the picture's format."""

    def __init__(self, gpu: Any) -> None:
        def kernel(label: str, fragment: str, target_format: str, settings: "struct.Struct | None") -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=[target_format],
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=fragment,
                push_constant_size=settings.size if settings else 0,
                label=label,
            )

        self.moving = kernel("motion-blur-moving", MOVING_SLANG, MOVING_FORMAT, _MOVING_SETTINGS)
        self.fastest_of_a_block = kernel(
            "motion-blur-blocks", fastest_of_a_block_slang(BLOCK_SHIFT, 0), MOTION_FORMAT, None
        )
        self.fastest_of_a_tile_by_shift = {
            shift: kernel(f"motion-blur-tiles-{shift}", fastest_of_a_block_slang(shift - BLOCK_SHIFT, 1), MOTION_FORMAT, None)
            for shift in (SMALL_TILE_SHIFT, LARGE_TILE_SHIFT)
        }
        self.fastest_around = kernel("motion-blur-around", FASTEST_AROUND_SLANG, MOTION_FORMAT, None)
        self.gather_by_picture_format = {
            picture_format: kernel(f"motion-blur-gather-{picture_format}", GATHER_SLANG, picture_format, _GATHER_SETTINGS)
            for picture_format in PICTURE_FORMATS
        }


class _DeclaredFor(NamedTuple):
    """What a declaration of the program is for: the format of each texture a frame brings, `None`
    for one it does not, and the side of its tiles."""

    picture: str
    motion: "str | None"
    depth: "str | None"
    mask: "str | None"
    tile_shift: int


class _MotionBlurDeclared(NamedTuple):
    """A declaration of the program, by what a frame sets of it."""

    declared_for: _DeclaredFor
    #: The import of each texture a frame brings, by the input it arrived on.
    imports: "dict[str, Any]"
    moving_settings: Any
    gather_settings: Any
    output_ring: NodeOutputTextureRing


class _MotionBlurProgram:
    """The frame program that blurs each picture. A texture of another format, one more or one less
    of them, or a picture that takes another size of tile declares it again; another size of
    picture or shutter angle does not."""

    def __init__(self, kernels: _MotionBlurKernels) -> None:
        self._kernels = kernels
        self._program: Any = None
        self._declared: "_MotionBlurDeclared | None" = None
        self._output_ring_by_format = {
            picture_format: NodeOutputTextureRing(picture_format, _DRAWN_AND_SAMPLED_USAGE)
            for picture_format in PICTURE_FORMATS
        }

    def blur(
        self, frame_ctx: RuntimeContextLimitedAccess, brought: "dict[str, Texture]", share_smeared: float
    ) -> "Any | None":
        """Blur `brought["picture"]` by `share_smeared` of its `motion`, with its `depth` and `mask`
        where it has them, and answer the texture drawn into; with no `motion` it is drawn as it is.
        `None` where the GPU still wrote one of them, and the frame read the one before it."""
        if self._program is None:
            self._program = frame_ctx.gpu_limited_access.frame_program("motion blur")
        picture = brought["picture"]
        tile_shift = SMALL_TILE_SHIFT if picture.height <= TALLEST_WITH_SMALL_TILES else LARGE_TILE_SHIFT
        declared_for = _DeclaredFor(
            *(brought[name].format if name in brought else None for name in ("picture", "motion", "depth", "mask")),
            tile_shift if "motion" in brought else SMALL_TILE_SHIFT,
        )
        declared = self._declared
        if declared is None or declared.declared_for != declared_for:
            self._declared = None
            declared = self._declared = self._declare(declared_for, (picture.width, picture.height))
        try:
            with self._program.frame() as this_frame:
                this_frame.set_extent(picture.width, picture.height)
                for name, imported in declared.imports.items():
                    this_frame.import_frame(imported, brought[name].surface_id)
                motion = brought.get("motion")
                if motion is not None:
                    # The motion is in its own pixels, half of it each way from where a pixel is.
                    shutter_share = (
                        0.5 * share_smeared * picture.width / motion.width,
                        0.5 * share_smeared * picture.height / motion.height,
                    )
                    this_frame.set(
                        declared.moving_settings,
                        _MOVING_SETTINGS.pack(
                            *shutter_share, float(1 << tile_shift), int("depth" in brought), int("mask" in brought)
                        ),
                    )
                this_frame.set(
                    declared.gather_settings,
                    _GATHER_SETTINGS.pack(int(picture.format == SRGB_FORMAT), int(motion is not None), tile_shift),
                )
        except Exception as failure:
            if isinstance(failure, FrameProgramRefused):
                # A program the engine invalidated is refused every frame until it is declared again.
                self._declared = None
            raise
        for completed in this_frame.gpu_times_of_completed_ticks:
            frame_ctx.report_timing(
                MOTION_BLUR_TIMING, sum(milliseconds for _, milliseconds in completed.gpu_time_of_each_pass)
            )
        # The runtime may be older than this node, and not say what a frame read.
        surface_id_read_by = getattr(this_frame, "surface_id_read_by", None)
        if surface_id_read_by is not None and any(
            surface_id_read_by(imported) != brought[name].surface_id for name, imported in declared.imports.items()
        ):
            return None
        return self._program.exported(declared.output_ring)

    def _declare(self, declared_for: _DeclaredFor, extent: "tuple[int, int]") -> _MotionBlurDeclared:
        output_ring = self._output_ring_by_format[declared_for.picture]
        tile_shift = declared_for.tile_shift
        with self._program.declare(extent=extent) as declaration:
            imports = {
                name: declaration.imported(name, "texture", texture_format, _SAMPLED_USAGE)
                for name, texture_format in declared_for._asdict().items()
                if name != "tile_shift" and texture_format is not None and (name == "picture" or declared_for.motion)
            }
            picture = imports["picture"]
            gather_settings = declaration.per_frame_bytes("gather settings", bytes(_GATHER_SETTINGS.size))
            moving_settings = None
            # With no motion the last pass binds the picture in their place, and never reads it.
            moving = fastest_around = picture
            if declared_for.motion:
                moving_settings = declaration.per_frame_bytes("moving settings", bytes(_MOVING_SETTINGS.size))

                def draw(
                    kernel: Any, bindings: "dict[str, Any]", name: str, target_format: str, shift: int, settings: Any
                ) -> Any:
                    target = declaration.transient_of_the_extent(
                        name, target_format, _DRAWN_AND_SAMPLED_USAGE, shift=shift
                    )
                    declaration.draw(
                        kernel,
                        bindings=bindings,
                        color_targets=[target],
                        extent=declaration.of_the_extent(shift),
                        vertex_count=3,
                        push_constants=settings,
                        name="motion blur",
                    )
                    return target

                moving = draw(
                    self._kernels.moving,
                    {name: imports.get(name, picture) for name in ("picture", "motion", "depth", "mask")},
                    "moving",
                    MOVING_FORMAT,
                    0,
                    moving_settings,
                )
                blocks = draw(
                    self._kernels.fastest_of_a_block, {"source": moving}, "blocks", MOTION_FORMAT, BLOCK_SHIFT, None
                )
                tiles = draw(
                    self._kernels.fastest_of_a_tile_by_shift[tile_shift],
                    {"source": blocks},
                    "tiles",
                    MOTION_FORMAT,
                    tile_shift,
                    None,
                )
                fastest_around = draw(
                    self._kernels.fastest_around, {"tiles": tiles}, "around", MOTION_FORMAT, tile_shift, None
                )
            declaration.draw(
                self._kernels.gather_by_picture_format[declared_for.picture],
                bindings={"picture": picture, "moving": moving, "fastest_around": fastest_around},
                color_targets=[declaration.export_of_the_extent(output_ring)],
                extent=declaration.of_the_extent(),
                vertex_count=3,
                push_constants=gather_settings,
                name="motion blur",
            )
        return _MotionBlurDeclared(declared_for, imports, moving_settings, gather_settings, output_ring)


@node.meta(
    category="Filters",
    description=(
        "Blur what moves in a picture along its motion, as a film camera's shutter does. "
        "`shutter_angle` is how much of the time from one picture to the next the shutter is open: "
        "180, the film standard, is half of it, and 0 leaves the picture as it is.\n\n"
        "Link `motion` to how far each pixel moved: Scene Render's `motion` for its "
        "`scene_linear` picture, or an Optical flow node's for a camera's or an AI node's. "
        "Without it the picture is handed on as it came. A picture waits for its own motion, so with "
        "a node that finds the motion of only some pictures, those are the ones handed on.\n\n"
        "Link `depth`, Scene Render's or Estimate depth's, so what is in front blurs over what is "
        "behind; without it, what moves faster is taken to be in front. What `mask` covers in "
        "white does not blur: link Scene Render's `video_mask` to leave a presenter's video, which "
        "carries its own camera's blur.\n\n"
        "The picture is handed on in the format and color it came in. A 16-bit float one is read "
        "as light, and an 8-bit one as sRGB. Put this node before Bloom, and turn off Scene "
        "Render's own bloom, whose glow would be blurred too."
    ),
)
@node(execution="reactive")
def MotionBlur[Picture: Texture](
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[
        Annotated[Picture, StreamDelivery("newest"), Description("The picture to blur"), Label("Picture")]
    ],
    motion: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MOTION_FORMAT),
            StreamDelivery("newest"),
            Description(
                "How far each pixel of the picture moved since the one before, in pixels: red to the "
                "right, green down"
            ),
            Label("Motion"),
        ]
    ],
    depth: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(DEPTH_FORMAT),
            StreamDelivery("newest"),
            Description("How near each pixel of the picture is, nearer being brighter"),
            Label("Depth"),
        ]
    ],
    mask: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(*MASK_FORMATS),
            StreamDelivery("newest"),
            Description("Where the picture does not blur of its own motion: white covers it, black leaves it"),
            Label("Mask"),
        ]
    ],
    shutter_angle: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=360.0),
            FinishOff(0.0),
            Description(
                "How long the shutter is open, in degrees of the time from one picture to the next: "
                "360 is all of it, 0 blurs nothing"
            ),
            Label("Shutter angle"),
        ]
    ] = Input(180.0),
    blurred: OutputPin[
        Annotated[Picture, Description("The picture, blurred, in the format and color it came in"), Label("Blurred")]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on each frame of `picture` that has its `motion`, smeared along it for as long as the
    shutter is open; every frame, as it came, while no motion arrives or the shutter angle is 0."""
    program = _MotionBlurProgram(_MotionBlurKernels(ctx.gpu_full_access))
    pictures = PicturesOfOneFrame(of_one_picture=("motion",), of_one_or_every_picture=("depth", "mask"))
    pins = {"motion": motion, "depth": depth, "mask": mask}
    # When the last picture whose motion arrived was made, which the next motion is measured from.
    moved_since: "int | None" = None

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal moved_since
        pictures.arrived(picture.read(), {name: pin.read() for name, pin in pins.items()})
        share_open = min(max(shutter_angle.get(), 0.0), 360.0) / 360.0
        # With the shutter shut nothing blurs, and no picture waits.
        next_picture = pictures.next_to_draw(tuple(pins) if share_open > 0.0 else ())
        if next_picture is None:
            return
        frame, companions = next_picture
        if frame.format not in PICTURE_FORMATS:
            pictures.cannot_be_drawn(frame)
            raise ValueError(
                f"Motion Blur takes a picture in {' or '.join(PICTURE_FORMATS)}, and `picture` brought one in "
                f"{frame.format}. To fix: have the node before it hand on one of them."
            )
        brought = {"picture": frame}
        share_smeared = share_open
        if companions["motion"] is not None and share_open > 0.0:
            brought |= {name: texture for name, texture in companions.items() if texture is not None}
            if moved_since is not None:
                # A node that finds the motion of only some pictures measures it over several.
                share_smeared /= pictures.pictures_since(moved_since, frame.timestamp_ns)
        try:
            texture = program.blur(frame_ctx, brought, share_smeared)
        except Exception:
            pictures.cannot_be_drawn(frame)
            raise
        if texture is None:
            # The GPU had yet to finish one of them: they are named again in the next run.
            return
        pictures.drawn(frame)
        if "motion" in brought:
            moved_since = frame.timestamp_ns
        blurred.write(TextureToWrite.of_texture(texture, frame.color), timestamp_ns=frame.timestamp_ns)

    return each_frame
