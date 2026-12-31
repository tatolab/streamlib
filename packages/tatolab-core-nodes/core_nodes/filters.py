# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Picture nodes that read a pixel's neighbors: blur, edges, keys and looks."""

from __future__ import annotations

from typing import Annotated

from tatolab.sdk import Color, FinishOff, Texture, node


@node.meta(
    category="Filters",
    description="Soften a picture. Radius is a fraction of its height: 0.01 is gentle, 0.05 is heavy. Chain two for a smoother blur.",
)
@node.shader(
    """
float4 Blur(ImageInput image, float radius)
{
    float2 reach = float2(radius, radius) * float2(0.5625, 1.0);
    float4 sum = image.pixel * 0.16;
    for (int tap = 0; tap < 12; tap++)
    {
        float angle = 6.2831853 * float(tap) / 12.0;
        float ring = (tap % 2 == 0) ? 1.0 : 0.5;
        sum += image.sample(image.uv + float2(cos(angle), sin(angle)) * reach * ring) * 0.07;
    }
    return sum;
}
""",
)
def Blur(image: Texture, radius: float = 0.01) -> Texture: ...  # noqa: N802


@node.meta(category="Filters", description="Crisp up edges and fine detail.")
@node.shader(
    """
float4 Sharpen(ImageInput image, float amount, float radius)
{
    float2 reach = float2(radius, radius) * float2(0.5625, 1.0);
    float4 around = image.sample(image.uv + float2(reach.x, 0.0)) + image.sample(image.uv - float2(reach.x, 0.0))
        + image.sample(image.uv + float2(0.0, reach.y)) + image.sample(image.uv - float2(0.0, reach.y));
    float3 color = image.pixel.rgb + (image.pixel.rgb - around.rgb * 0.25) * amount;
    return float4(saturate(color), image.pixel.a);
}
""",
)
def Sharpen(  # noqa: N802
    image: Texture, amount: float = 1.0, radius: float = 0.002
) -> Texture: ...


@node.meta(
    category="Filters",
    description="Draw only the outlines in a picture: white lines where brightness changes, black elsewhere.",
)
@node.shader(
    """
float EdgeDetect_luma(float4 pixel)
{
    return dot(pixel.rgb, float3(0.2126, 0.7152, 0.0722));
}

float4 EdgeDetect(ImageInput image, float strength, float radius)
{
    float2 reach = float2(radius, radius) * float2(0.5625, 1.0);
    float left = EdgeDetect_luma(image.sample(image.uv - float2(reach.x, 0.0)));
    float right = EdgeDetect_luma(image.sample(image.uv + float2(reach.x, 0.0)));
    float up = EdgeDetect_luma(image.sample(image.uv - float2(0.0, reach.y)));
    float down = EdgeDetect_luma(image.sample(image.uv + float2(0.0, reach.y)));
    float edge = saturate(length(float2(right - left, down - up)) * strength);
    return float4(edge, edge, edge, image.pixel.a);
}
""",
)
def EdgeDetect(  # noqa: N802
    image: Texture, strength: float = 4.0, radius: float = 0.002
) -> Texture: ...


@node.meta(
    category="Filters",
    description="Turn a picture into big square blocks. Fewer cells across means bigger blocks.",
)
@node.shader(
    """
float4 Pixelate(ImageInput image, float cells_across)
{
    float2 cells = float2(max(cells_across, 1.0), max(cells_across, 1.0) * 0.5625);
    return image.sample((floor(image.uv * cells) + 0.5) / cells);
}
""",
)
def Pixelate(image: Texture, cells_across: float = 64.0) -> Texture: ...  # noqa: N802


@node.meta(
    category="Filters",
    description="Bend a picture using another one as a map: the map's red pushes pixels sideways, its green up and down. Try Noise as the map.",
)
@node.shader(
    """
float4 Displace(ImageInput image, ImageInput map, float amount)
{
    float2 push = (map.sample(image.uv).rg - 0.5) * amount;
    return image.sample(image.uv + push);
}
""",
)
def Displace(image: Texture, map: Texture, amount: float = 0.1) -> Texture: ...  # noqa: N802, A002


@node.meta(
    category="Filters",
    description="Pull the red and blue apart for a glitchy, out-of-register look. Angle is in turns: 0.25 is straight up.",
)
@node.shader(
    """
float4 RgbSplit(ImageInput image, float amount, float angle)
{
    float2 offset = float2(cos(angle * 6.2831853), sin(angle * 6.2831853)) * amount;
    float red = image.sample(image.uv + offset).r;
    float blue = image.sample(image.uv - offset).b;
    return float4(red, image.pixel.g, blue, image.pixel.a);
}
""",
)
def RgbSplit(image: Texture, amount: float = 0.005, angle: float = 0.0) -> Texture: ...  # noqa: N802


def vignette_shade_function(node_name: str) -> str:
    """The Slang function `<node_name>_vignette_shade`: how much of a pixel's light the vignette
    takes, from 0 inside `size` to 1 past `size + softness`, measured from the middle out to the
    frame's far edge. Each node names its own copy, so two of them share one kernel."""
    return f"""
float {node_name}_vignette_shade(float2 uv, float size, float softness)
{{
    float distance_from_center = length((uv - 0.5) * float2(1.0, 0.5625)) * 2.0;
    return smoothstep(size, size + max(softness, 0.0001), distance_from_center);
}}
"""


@node.meta(
    category="Filters",
    description="Darken the corners of a picture to draw the eye to the middle.",
)
@node.shader(
    vignette_shade_function("Vignette")
    + """
float4 Vignette(ImageInput image, float amount, float size, float softness)
{
    float shade = Vignette_vignette_shade(image.uv, size, softness);
    return float4(image.pixel.rgb * (1.0 - shade * saturate(amount)), image.pixel.a);
}
""",
)
def Vignette(  # noqa: N802
    image: Texture, amount: float = 0.6, size: float = 0.5, softness: float = 0.5
) -> Texture: ...


@node.meta(
    category="Filters",
    description="Give a picture a filmed feel: darken its corners with vignette_amount and add moving grain with grain_amount. Both start off, leaving the picture as it was. The grain changes grain_rate times a second, by each frame's own time: 24 reads as film, 60 changes it every frame. grain_like_film turns even noise into film's: clumps of several sizes, a little apart in each color, and faint in the darkest and the brightest parts.",
)
@node.shader(
    vignette_shade_function("FilmFinish")
    + """
float FilmFinish_hash(float3 lattice_point)
{
    lattice_point = frac(lattice_point * float3(0.1031, 0.1030, 0.0973));
    lattice_point += dot(lattice_point, lattice_point.yzx + 33.33);
    return frac((lattice_point.x + lattice_point.y) * lattice_point.z);
}

float FilmFinish_grain(float2 uv, float grain_size, float frame)
{
    float2 position = uv * float2(1920.0, 1080.0) / max(grain_size, 0.25);
    float2 cell = floor(position);
    float2 within = frac(position);
    within = within * within * (3.0 - 2.0 * within);
    float near = lerp(FilmFinish_hash(float3(cell, frame)), FilmFinish_hash(float3(cell + float2(1.0, 0.0), frame)), within.x);
    float far = lerp(FilmFinish_hash(float3(cell + float2(0.0, 1.0), frame)), FilmFinish_hash(float3(cell + float2(1.0, 1.0), frame)), within.x);
    return lerp(near, far, within.y) - 0.5;
}

// Grains lie on one another in clumps: three layers of them, each coarser than the last and turned
// against it, so no row of cells shows. Each color has grain of its own beside what they share.
float3 FilmFinish_grain_of_film(float2 uv, float grain_size, float frame)
{
    float4 clumps = 0.0;
    float2 turned = uv * float2(1.0, 0.5625);
    for (int layer = 0; layer < 3; ++layer)
    {
        turned = mul(float2x2(0.7986, -0.6018, 0.6018, 0.7986), turned);
        float2 at = (turned + 3.0) * float2(1.0, 1.0 / 0.5625);
        float size = grain_size * (1.0 + 0.9 * layer * layer);
        for (int color = 0; color < 4; ++color)
        {
            clumps[color] += FilmFinish_grain(at + color * 0.37, size, frame + layer * 7.0) * (0.95 - 0.22 * layer);
        }
    }
    return (clumps.a * 0.8 + clumps.rgb * 0.6) * float3(1.0, 0.9, 1.25);
}

float4 FilmFinish(ImageInput image, float vignette_amount, float vignette_size, float vignette_softness, float grain_amount, float grain_size, float grain_rate, float grain_like_film)
{
    float3 color = image.pixel.rgb;
    if (vignette_amount > 0.0)
    {
        color *= 1.0 - FilmFinish_vignette_shade(image.uv, vignette_size, vignette_softness) * saturate(vignette_amount);
    }
    if (grain_amount > 0.0)
    {
        float luma = dot(color, float3(0.2126, 0.7152, 0.0722));
        float midtones = 1.0 - abs(saturate(luma) * 2.0 - 1.0) * 0.6;
float frame = floor(image.time * max(grain_rate, 0.0));
        float3 grain = grain_like_film < 1.0 ? FilmFinish_grain(image.uv, grain_size, frame) * midtones : 0.0;
        if (grain_like_film > 0.0)
        {
            float3 seen = saturate(color);
            float3 of_film = FilmFinish_grain_of_film(image.uv, grain_size, frame) * sqrt(4.0 * seen * (1.0 - seen));
            grain = lerp(grain, of_film, saturate(grain_like_film));
        }
        color += grain * grain_amount;
    }
    return float4(color, image.pixel.a);
}
""",
)
def FilmFinish(  # noqa: N802
    image: Texture,
    vignette_amount: Annotated[float, FinishOff(0.0)] = 0.0,
    vignette_size: float = 0.5,
    vignette_softness: float = 0.5,
    grain_amount: Annotated[float, FinishOff(0.0)] = 0.0,
    grain_size: float = 1.0,
    grain_rate: float = 24.0,
    grain_like_film: float = 0.0,
) -> Texture: ...


@node.meta(
    category="Filters",
    description="Make one color see-through, such as a green screen. Layer the result over a background with Over.",
)
@node.shader(
    """
float4 ChromaKey(ImageInput image, float4 key, float tolerance, float softness)
{
    float2 pixel_chroma = image.pixel.rg - image.pixel.b;
    float2 key_chroma = key.rg - key.b;
    float distance_from_key = length(pixel_chroma - key_chroma);
    float keep = smoothstep(tolerance, tolerance + max(softness, 0.0001), distance_from_key);
    return float4(image.pixel.rgb, image.pixel.a * keep);
}
""",
)
def ChromaKey(  # noqa: N802
    image: Texture,
    key: Color = Color(0.0, 1.0, 0.0, 1.0),
    tolerance: float = 0.4,
    softness: float = 0.1,
) -> Texture: ...


@node.meta(
    category="Filters",
    description="Make the dark parts of a picture see-through, keeping the bright parts.",
)
@node.shader(
    """
float4 LumaKey(ImageInput image, float threshold, float softness)
{
    float luma = dot(image.pixel.rgb, float3(0.2126, 0.7152, 0.0722));
    float keep = smoothstep(threshold, threshold + max(softness, 0.0001), luma);
    return float4(image.pixel.rgb, image.pixel.a * keep);
}
""",
)
def LumaKey(  # noqa: N802
    image: Texture, threshold: float = 0.2, softness: float = 0.1
) -> Texture: ...
