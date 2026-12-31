# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`DepthOfField`: what is nearer or farther than a lens is focused on blurs, as a camera's lens blurs it.

A point out of focus covers a disc of the picture. The disc grows with how far the point's place in
`depth` is from what is in focus, which is exact for a lens and a depth that falls as 1 over the
distance does, as Scene Render's. The blur is gathered at half the picture's size, as Jimenez lays
out ("Next Generation Post Processing in Call of Duty: Advanced Warfare", 2014), in two layers:
what is behind the focus, which nothing in focus bleeds into, and what is in front of it, whose
discs spread over what they stand before. Where the picture is in focus it is handed on as it came.

The blur is worked out in light, so a small bright lamp opens into a bright disc: a 16-bit float
picture holds light already, and an 8-bit one is taken from sRGB and back.
"""

from __future__ import annotations

import math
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

__all__ = ["DepthOfField"]

DEPTH_FORMAT = "r32_float"
LAYER_FORMAT = "rgba16_float"
REACH_FORMAT = "r16_float"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
_SAMPLED_USAGE = ["texture_binding"]
#: What the node reports the GPU's time on a frame's passes as.
DEPTH_OF_FIELD_TIMING = "depth of field"

#: A tile's side is 2 to this power pixels of the picture, which is also the largest disc's radius:
#: in a picture up to `TALLEST_WITH_SMALL_TILES` rows tall, and in a taller one.
SMALL_TILE_SHIFT, LARGE_TILE_SHIFT = 5, 6
TALLEST_WITH_SMALL_TILES = 1440
#: The first pass over the discs takes the largest of blocks of the half-size picture 2 to this
#: power texels a side.
BLOCK_SHIFT = 2
#: The rings of samples a disc is gathered from, and how many the first holds; each holds as many more.
RINGS, FIRST_RING = 3, 8
SAMPLES = FIRST_RING * RINGS * (RINGS + 1) // 2
#: The radius of a disc, in the picture's pixels, from which the blurred picture starts to stand in
#: for the sharp one, and where it wholly does.
BLUR_FROM, BLUR_WHOLE = 0.6, 1.8

#: `float blur; float depth_in_focus; float largest; uint picture_is_srgb;`: `blur` is a disc's
#: radius in the picture's pixels for each 1 of depth, behind the focus above 0.
_SETTINGS = struct.Struct("<3fI")

_SETTINGS_SLANG = """
struct Lens {
    float blur;
    float depth_in_focus;
    float largest;
    uint picture_is_srgb;
};
[[vk::push_constant]] ConstantBuffer<Lens> lens;

// The radius of the disc a point at `depth` covers, in the picture's pixels: below 0 in front of the
// focus, above 0 behind it. Not a number is in focus.
float disc_of(float depth) {
    float radius = clamp((lens.depth_in_focus - depth) * lens.blur, -lens.largest, lens.largest);
    return abs(radius) >= 0.0 ? radius : 0.0;
}

float depth_at(Sampler2D depths, float2 uv) {
    uint width, height;
    depths.GetDimensions(width, height);
    return depths.Load(int3(int2(uv * float2(float(width), float(height))), 0)).r;
}
"""

#: The picture at half its size: its light, and in alpha its disc's radius in its own texels. Of four
#: pixels the frontmost says how large, and those out of focus otherwise lend little light.
HALVED_SLANG = f"""
{LIGHT_OF_A_PICTURE_SLANG}
{_SETTINGS_SLANG}
[[vk::binding(0, 0)]] Sampler2D picture;
[[vk::binding(1, 0)]] Sampler2D depth;

float4 main(float4 position : SV_Position) : SV_Target0 {{
    uint width, height;
    picture.GetDimensions(width, height);
    float2 size = float2(float(width), float(height));
    int2 first = int2(position.xy) * 2;
    float discs[4];
    float3 lights[4];
    float frontmost = 1e9;
    for (int index = 0; index < 4; index++) {{
        int2 pixel = min(first + int2(index & 1, index >> 1), int2(size) - 1);
        lights[index] = light_of(picture.Load(int3(pixel, 0)), lens.picture_is_srgb != 0u);
        discs[index] = disc_of(depth_at(depth, (float2(pixel) + 0.5) / size));
        frontmost = min(frontmost, discs[index]);
    }}
    float3 light = float3(0.0, 0.0, 0.0);
    float weights = 0.0;
    for (int index = 0; index < 4; index++) {{
        float weight = max(1.0 - 0.5 * abs(discs[index] - frontmost), 0.001);
        light += min(lights[index], {BRIGHTEST_LIGHT}) * weight;
        weights += weight;
    }}
    return float4(light / weights, frontmost * 0.5);
}}
"""


def largest_of_a_block_slang(shift: int, binding: int, in_front: str) -> str:
    """The largest disc in front of the focus in each block of `source`, 2 to the power `shift`
    texels a side, the last block along each side taking the texels left over; `in_front` reads it
    from a texel. Read through `binding`, so two of these passes' kernels compile apart."""
    return f"""
[[vk::binding({binding}, 0)]] Sampler2D source;

float main(float4 position : SV_Position) : SV_Target0 {{
    uint width, height;
    source.GetDimensions(width, height);
    int2 size = int2(int(width), int(height));
    int2 blocks = max(size >> {shift}, int2(1, 1));
    int2 block = int2(position.xy);
    int2 first = block << {shift};
    int2 end = int2(block.x >= blocks.x - 1 ? size.x : first.x + {1 << shift},
                    block.y >= blocks.y - 1 ? size.y : first.y + {1 << shift});
    float largest = 0.0;
    for (int y = first.y; y < end.y; y++) {{
        for (int x = first.x; x < end.x; x++) largest = max(largest, {in_front});
    }}
    return largest;
}}
"""


#: The largest disc in front of the focus of a tile and the eight around it.
LARGEST_AROUND_SLANG = """
[[vk::binding(0, 0)]] Sampler2D tiles;

float main(float4 position : SV_Position) : SV_Target0 {
    uint width, height;
    tiles.GetDimensions(width, height);
    int2 last = int2(int(width), int(height)) - 1;
    float largest = 0.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            largest = max(largest, tiles.Load(int3(clamp(int2(position.xy) + int2(x, y), int2(0, 0), last), 0)).r);
        }
    }
    return largest;
}
"""


def _samples_of_a_disc() -> str:
    """The places of the samples in a disc of radius 1, and how far out each is."""
    rows = []
    for ring in range(1, RINGS + 1):
        for index in range(FIRST_RING * ring):
            around = 2.0 * math.pi * (index + 0.5 * (ring % 2)) / (FIRST_RING * ring)
            out = ring / RINGS
            rows.append(f"float3({out * math.cos(around):.6f}, {out * math.sin(around):.6f}, {out:.6f})")
    return ", ".join(rows)


#: The two layers: the light behind the focus, its alpha 1 where there is any, and that in front of
#: it, premultiplied by how much of the texel it covers.
GATHERED_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D halved;
[[vk::binding(1, 0)]] Sampler2D largest_around;

static const int SAMPLES = {SAMPLES};
static const float3 PLACES[SAMPLES] = {{ {_samples_of_a_disc()} }};

struct Layers {{
    float4 behind : SV_Target0;
    float4 in_front : SV_Target1;
}};

Layers main(float4 position : SV_Position) {{
    uint width, height;
    halved.GetDimensions(width, height);
    float2 texel = 1.0 / float2(float(width), float(height));
    float2 uv = position.xy * texel;
    float4 here = halved.Load(int3(int2(position.xy), 0));
    Layers layers;
    layers.behind = float4(0.0, 0.0, 0.0, 0.0);
    layers.in_front = float4(0.0, 0.0, 0.0, 0.0);

    // Behind the focus: a texel takes from its own disc what is as far out of focus, and nothing sharp.
    if (here.a > 0.0) {{
        float4 gathered = float4(here.rgb, 1.0);
        if (here.a > 0.25) {{
            for (int index = 0; index < SAMPLES; index++) {{
                float4 there = halved.SampleLevel(uv + PLACES[index].xy * here.a * texel, 0.0);
                float weight = saturate(there.a - PLACES[index].z * here.a + 1.0) * step(0.05, there.a);
                gathered += float4(there.rgb, 1.0) * weight;
            }}
        }}
        layers.behind = float4(gathered.rgb / gathered.a, 1.0);
    }}

    // In front of it: every disc near enough to reach here covers a share of this texel, its light
    // spread over the whole disc.
    uint across, down;
    largest_around.GetDimensions(across, down);
    float reach = largest_around.SampleLevel(uv, 0.0).r;
    if (reach > 0.25) {{
        // What each sample stands for of the disc searched, in texels.
        float share = reach * reach / float(SAMPLES + 1);
        float own = max(-here.a, 0.0);
        float covered = own > 0.0 ? share / max(own * own, 0.5) : 0.0;
        float4 gathered = float4(here.rgb, 1.0) * covered;
        for (int index = 0; index < SAMPLES; index++) {{
            float4 there = halved.SampleLevel(uv + PLACES[index].xy * reach * texel, 0.0);
            float radius = -there.a;
            if (radius <= 0.0) continue;
            float weight = saturate(radius - PLACES[index].z * reach + 1.0) * share / max(radius * radius, 0.5);
            gathered += float4(there.rgb, 1.0) * weight;
        }}
        if (gathered.a > 0.0) {{
            float cover = saturate(gathered.a);
            layers.in_front = float4(gathered.rgb / gathered.a * cover, cover);
        }}
    }}
    return layers;
}}
"""

#: The gaps between the samples of the two layers filled from around each texel.
FILLED_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D halved;
[[vk::binding(1, 0)]] Sampler2D behind;
[[vk::binding(2, 0)]] Sampler2D in_front;
[[vk::binding(3, 0)]] Sampler2D largest_around;

struct Layers {{
    float4 behind : SV_Target0;
    float4 in_front : SV_Target1;
}};

Layers main(float4 position : SV_Position) {{
    uint width, height;
    halved.GetDimensions(width, height);
    float2 texel = 1.0 / float2(float(width), float(height));
    float2 uv = position.xy * texel;
    int3 pixel = int3(int2(position.xy), 0);
    float disc = halved.Load(pixel).a;
    // Half the way from one ring of samples to the next.
    float2 apart = float2(max(disc, 0.0), largest_around.SampleLevel(uv, 0.0).r) * {0.5 / RINGS:.6f};
    float4 far = behind.Load(pixel);
    float4 near = in_front.Load(pixel);
    float weights = 1.0;
    for (int index = 0; index < 8; index++) {{
        float around = 0.785398 * float(index);
        float2 way = float2(cos(around), sin(around));
        far += behind.SampleLevel(uv + way * apart.x * texel, 0.0) * step(0.5, apart.x * 2.0);
        near += in_front.SampleLevel(uv + way * apart.y * texel, 0.0);
    }}
    Layers layers;
    layers.behind = far.a > 0.0 ? far / far.a : float4(0.0, 0.0, 0.0, 0.0);
    layers.in_front = near / 9.0;
    return layers;
}}
"""

#: The sharp picture, under it what is behind the focus and over it what is in front.
LAID_OVER_SLANG = f"""
{LIGHT_OF_A_PICTURE_SLANG}
{_SETTINGS_SLANG}
[[vk::binding(0, 0)]] Sampler2D picture;
[[vk::binding(1, 0)]] Sampler2D depth;
[[vk::binding(2, 0)]] Sampler2D behind;
[[vk::binding(3, 0)]] Sampler2D in_front;

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int3 pixel = int3(int2(position.xy), 0);
    float4 as_it_came = picture.Load(pixel);
    if (lens.blur == 0.0) return as_it_came;
    uint width, height;
    picture.GetDimensions(width, height);
    float2 uv = position.xy / float2(float(width), float(height));
    float disc = disc_of(depth_at(depth, uv));
    float4 far = behind.SampleLevel(uv, 0.0);
    float4 near = in_front.SampleLevel(uv, 0.0);
    float blurred = smoothstep({BLUR_FROM}, {BLUR_WHOLE}, disc) * step(0.001, far.a);
    // A pixel that is itself in front of the focus is covered as far as it is out of it.
    float covered = near.a > 0.001 ? max(near.a, smoothstep({BLUR_FROM}, {BLUR_WHOLE}, -disc)) : 0.0;
    if (blurred <= 0.0 && covered <= 0.001) return as_it_came;
    float3 light = light_of(as_it_came, lens.picture_is_srgb != 0u);
    if (blurred > 0.0) light = lerp(light, far.rgb / far.a, blurred);
    if (covered > 0.001) light = lerp(light, near.rgb / near.a, covered);
    light = clamp(light, 0.0, {BRIGHTEST_LIGHT});
    if (lens.picture_is_srgb != 0u) {{
        light = as_it_came.a > 0.0 ? linear_to_srgb(light / as_it_came.a) * as_it_came.a : float3(0.0, 0.0, 0.0);
    }}
    return float4(light, as_it_came.a);
}}
"""


class _DepthOfFieldKernels:
    """The kernels the blur draws with: only the last one's target follows the picture's format."""

    def __init__(self, gpu: Any) -> None:
        def kernel(label: str, fragment: str, target_formats: "list[str]", takes_the_lens: bool = False) -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=target_formats,
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=fragment,
                push_constant_size=_SETTINGS.size if takes_the_lens else 0,
                label=label,
            )

        self.halved = kernel("depth-of-field-halved", HALVED_SLANG, [LAYER_FORMAT], True)
        self.largest_of_a_block = kernel(
            "depth-of-field-blocks",
            largest_of_a_block_slang(BLOCK_SHIFT, 0, "-source.Load(int3(x, y, 0)).a"),
            [REACH_FORMAT],
        )
        self.largest_of_a_tile_by_shift = {
            shift: kernel(
                f"depth-of-field-tiles-{shift}",
                largest_of_a_block_slang(shift - 1 - BLOCK_SHIFT, 1, "source.Load(int3(x, y, 0)).r"),
                [REACH_FORMAT],
            )
            for shift in (SMALL_TILE_SHIFT, LARGE_TILE_SHIFT)
        }
        self.largest_around = kernel("depth-of-field-around", LARGEST_AROUND_SLANG, [REACH_FORMAT])
        self.gathered = kernel("depth-of-field-gathered", GATHERED_SLANG, [LAYER_FORMAT, LAYER_FORMAT])
        self.filled = kernel("depth-of-field-filled", FILLED_SLANG, [LAYER_FORMAT, LAYER_FORMAT])
        self.laid_over_by_picture_format = {
            picture_format: kernel(f"depth-of-field-laid-over-{picture_format}", LAID_OVER_SLANG, [picture_format], True)
            for picture_format in PICTURE_FORMATS
        }


class _DeclaredFor(NamedTuple):
    """What a declaration of the program is for: the format of the picture, that of its depth, `None`
    where the picture is handed on as it came, and the side of its tiles."""

    picture: str
    depth: "str | None"
    tile_shift: int


class _DepthOfFieldDeclared(NamedTuple):
    """A declaration of the program, by what a frame sets of it."""

    declared_for: _DeclaredFor
    #: The import of each texture a frame brings, by the input it arrived on.
    imports: "dict[str, Any]"
    settings: Any
    output_ring: NodeOutputTextureRing


class _DepthOfFieldProgram:
    """The frame program that blurs each picture. A texture of another format, or a picture that
    takes another size of tile, declares it again; another size of picture or lens does not."""

    def __init__(self, kernels: _DepthOfFieldKernels) -> None:
        self._kernels = kernels
        self._program: Any = None
        self._declared: "_DepthOfFieldDeclared | None" = None
        self._output_ring_by_format = {
            picture_format: NodeOutputTextureRing(picture_format, _DRAWN_AND_SAMPLED_USAGE)
            for picture_format in PICTURE_FORMATS
        }

    def blur(
        self, frame_ctx: RuntimeContextLimitedAccess, picture: Texture, depth: "Texture | None", blur: float, depth_in_focus: float
    ) -> "Any | None":
        """Blur `picture` by how far its `depth` is from `depth_in_focus`, a depth 1 away covering a
        disc `blur` of the picture's height across, and answer the texture drawn into; with no
        `depth` it is drawn as it is. `None` where
        the GPU still wrote one of them, and the frame read the one before it."""
        if self._program is None:
            self._program = frame_ctx.gpu_limited_access.frame_program("depth of field")
        tile_shift = SMALL_TILE_SHIFT if picture.height <= TALLEST_WITH_SMALL_TILES else LARGE_TILE_SHIFT
        declared_for = (
            _DeclaredFor(picture.format, None, SMALL_TILE_SHIFT)
            if depth is None
            else _DeclaredFor(picture.format, depth.format, tile_shift)
        )
        declared = self._declared
        if declared is None or declared.declared_for != declared_for:
            self._declared = None
            declared = self._declared = self._declare(declared_for, (picture.width, picture.height))
        brought = {"picture": picture, "depth": depth}
        try:
            with self._program.frame() as this_frame:
                this_frame.set_extent(picture.width, picture.height)
                for name, imported in declared.imports.items():
                    this_frame.import_frame(imported, brought[name].surface_id)
                this_frame.set(
                    declared.settings,
                    _SETTINGS.pack(
                        0.0 if depth is None else 0.5 * blur * picture.height,
                        depth_in_focus,
                        float(1 << tile_shift),
                        int(picture.format == SRGB_FORMAT),
                    ),
                )
        except Exception as failure:
            if isinstance(failure, FrameProgramRefused):
                # A program the engine invalidated is refused every frame until it is declared again.
                self._declared = None
            raise
        for completed in this_frame.gpu_times_of_completed_ticks:
            frame_ctx.report_timing(
                DEPTH_OF_FIELD_TIMING, sum(milliseconds for _, milliseconds in completed.gpu_time_of_each_pass)
            )
        # The runtime may be older than this node, and not say what a frame read.
        surface_id_read_by = getattr(this_frame, "surface_id_read_by", None)
        if surface_id_read_by is not None and any(
            surface_id_read_by(imported) != brought[name].surface_id for name, imported in declared.imports.items()
        ):
            return None
        return self._program.exported(declared.output_ring)

    def _declare(self, declared_for: _DeclaredFor, extent: "tuple[int, int]") -> _DepthOfFieldDeclared:
        output_ring = self._output_ring_by_format[declared_for.picture]
        tile_shift, kernels = declared_for.tile_shift, self._kernels
        with self._program.declare(extent=extent) as declaration:
            picture = declaration.imported("picture", "texture", declared_for.picture, _SAMPLED_USAGE)
            imports = {"picture": picture}
            if declared_for.depth is not None:
                imports["depth"] = declaration.imported("depth", "texture", declared_for.depth, _SAMPLED_USAGE)
            settings = declaration.per_frame_bytes("lens", bytes(_SETTINGS.size))

            def draw(
                kernel: Any, bindings: "dict[str, Any]", names: "list[str]", target_format: str, shift: int, pushed: Any = None
            ) -> "list[Any]":
                targets = [
                    declaration.transient_of_the_extent(name, target_format, _DRAWN_AND_SAMPLED_USAGE, shift=shift)
                    for name in names
                ]
                declaration.draw(
                    kernel,
                    bindings=bindings,
                    color_targets=targets,
                    extent=declaration.of_the_extent(shift),
                    vertex_count=3,
                    push_constants=pushed,
                    name="depth of field",
                )
                return targets

            # With no depth the last pass binds the picture in their place, and never reads it.
            depth = behind = in_front = picture
            if declared_for.depth is not None:
                depth = imports["depth"]
                (halved,) = draw(kernels.halved, {"picture": picture, "depth": depth}, ["halved"], LAYER_FORMAT, 1, settings)
                (blocks,) = draw(kernels.largest_of_a_block, {"source": halved}, ["blocks"], REACH_FORMAT, 1 + BLOCK_SHIFT)
                (tiles,) = draw(
                    kernels.largest_of_a_tile_by_shift[tile_shift], {"source": blocks}, ["tiles"], REACH_FORMAT, tile_shift
                )
                (around,) = draw(kernels.largest_around, {"tiles": tiles}, ["around"], REACH_FORMAT, tile_shift)
                behind, in_front = draw(
                    kernels.gathered, {"halved": halved, "largest_around": around}, ["behind", "in front"], LAYER_FORMAT, 1
                )
                behind, in_front = draw(
                    kernels.filled,
                    {"halved": halved, "behind": behind, "in_front": in_front, "largest_around": around},
                    ["behind filled", "in front filled"],
                    LAYER_FORMAT,
                    1,
                )
            declaration.draw(
                kernels.laid_over_by_picture_format[declared_for.picture],
                bindings={"picture": picture, "depth": depth, "behind": behind, "in_front": in_front},
                color_targets=[declaration.export_of_the_extent(output_ring)],
                extent=declaration.of_the_extent(),
                vertex_count=3,
                push_constants=settings,
                name="depth of field",
            )
        return _DepthOfFieldDeclared(declared_for, imports, settings, output_ring)


@node.meta(
    category="Filters",
    description=(
        "Blur what is nearer or farther than what is in focus, as a camera's lens does: a small "
        "bright light out of focus opens into a disc.\n\n"
        "Link `picture` and `depth` to Scene Render's `scene_linear` and `depth`, and "
        "`depth_in_focus` and `blur` to its `depth_in_focus` and `lens_blur`: they follow the scene "
        "camera's own focal length, f-stop and focus distance. Or set the two by hand, for a "
        "camera's video with an Estimate depth node's depth: `depth_in_focus` is the depth that "
        "stays sharp, and `blur` how fast the rest softens, 0 leaving the picture as it is. Without a depth the picture is handed on as it came.\n\n"
        "The picture is handed on in the format and color it came in. A 16-bit float one is read "
        "as light, and an 8-bit one as sRGB. Put this node before Motion blur and Bloom."
    ),
)
@node(execution="reactive")
def DepthOfField[Picture: Texture](
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[
        Annotated[Picture, StreamDelivery("newest"), Description("The picture to blur"), Label("Picture")]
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
    depth_in_focus: Input[
        Annotated[
            float,
            Description("What `depth` holds where the picture is in focus: nearer than it is larger"),
            Label("Depth in focus"),
        ]
    ] = Input(0.5),
    blur: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            FinishOff(0.0),
            Description(
                "How large a disc a point covers whose depth is 1 away from what is in focus, as a "
                "share of the picture's height; 0 blurs nothing"
            ),
            Label("Blur"),
        ]
    ] = Input(0.05),
    focused: OutputPin[
        Annotated[Picture, Description("The picture, blurred, in the format and color it came in"), Label("Focused")]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on each frame of `picture` that has its `depth`, blurred where it is out of focus; every
    frame, as it came, while `blur` is 0 or no depth arrives."""
    program = _DepthOfFieldProgram(_DepthOfFieldKernels(ctx.gpu_full_access))
    pictures = PicturesOfOneFrame(of_one_picture=(), of_one_or_every_picture=("depth",))

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        pictures.arrived(picture.read(), {"depth": depth.read()})
        # In focus everywhere, or with no depth arriving, no picture waits.
        blurs = blur.get() > 0.0
        next_picture = pictures.next_to_draw(("depth",) if blurs else ())
        if next_picture is None:
            return
        frame, companions = next_picture
        if frame.format not in PICTURE_FORMATS:
            pictures.cannot_be_drawn(frame)
            raise ValueError(
                f"Depth Of Field takes a picture in {' or '.join(PICTURE_FORMATS)}, and `picture` brought one in "
                f"{frame.format}. To fix: have the node before it hand on one of them."
            )
        try:
            texture = program.blur(
                frame_ctx, frame, companions["depth"] if blurs else None, blur.get(), depth_in_focus.get()
            )
        except Exception:
            pictures.cannot_be_drawn(frame)
            raise
        if texture is None:
            # The GPU had yet to finish one of them: they are named again in the next run.
            return
        pictures.drawn(frame)
        focused.write(TextureToWrite.of_texture(texture, frame.color), timestamp_ns=frame.timestamp_ns)

    return each_frame
