# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light that soaks into a Scene Render's skin, wax and the like, spread over each surface as it
travels inside it and comes out beside where it went in.

Each opaque surface light soaks into draws that light into a target of its own, before the material
colors it, beside its color and how far red, green and blue each travel (`materialx_soaked_light`).
Two passes then spread it, along the picture's rows and then its columns, each color as far as it
travels, and lay it over the picture's light in the material's color. Both walk outward from each
pixel along the surface as its depth says it runs, so light stays at its distance on a surface turned
away, and never leaves the surfaces it soaks into for what is beside or behind them.

How far light comes out from where it went in is Christensen and Burley's fit to what a path tracer
finds ("Approximate Reflectance Profiles for Efficient Subsurface Scattering", 2015), spread as a
separable blur as Jimenez et al. do ("Separable Subsurface Scattering", 2015): each pass weighs by what
the profile comes to across a line, which is exact for an edge of light that runs along the other's way.
"""

from __future__ import annotations

import struct
from typing import Any

from .materialx_soaked_light import SOAKED_COLOR, SOAKED_LIGHT, SOAKED_RADIUS, SOAKED_SHARE
from .scene_render_color_pass_outputs import renamed_entry_point
from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    HDR_BRIGHTEST,
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    FramePass,
)
from .scene_render_frame_program import PerFrame
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_occlusion import rays_of
from .scene_render_reflections import MARCH_OFFSET_SLANG

#: The light landing on what it soaks into, all of it whatever share soaks in, with how far red travels
#: in alpha, 0 where none soaks in.
LIGHT_SOAKED_IN = "light soaked in"
#: How far ahead of the eye the surface is, how many times as far as red green and blue travel, and the
#: color the light comes back in times the share of it that soaked in: the square root of each of its
#: three in eight bits of one whole number, which leaves an engine's four targets room for the surface's own two.
WHERE_LIGHT_SOAKED_IN = "where light soaked in"
#: The light soaked in, spread along the picture's rows.
SOAKED_LIGHT_ALONG_ROWS = "soaked light along rows"

#: What a surface light soaks into draws into beside the picture's light, in order.
SOAKED_LIGHT_OUTPUTS = (LIGHT_SOAKED_IN, WHERE_LIGHT_SOAKED_IN)
SOAKED_LIGHT_TARGETS = {
    LIGHT_SOAKED_IN: (HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE),
    WHERE_LIGHT_SOAKED_IN: ("rgba32_float", DRAWN_AND_READ_USAGE),
    SOAKED_LIGHT_ALONG_ROWS: (HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE),
}
#: The most of each of two lights one target takes, so that they add up to no more than it holds: what a
#: soaking surface mirrors and what comes out of it, or what soaks into it from the front and from behind.
BRIGHTEST_OF_EACH = HDR_BRIGHTEST / 2
SOAKED_LIGHT_OUTPUT_FORMATS = [SOAKED_LIGHT_TARGETS[name][0] for name in SOAKED_LIGHT_OUTPUTS]


def with_the_soaked_light_drawn_apart(source: str, telling_what_it_mirrors: bool) -> str:
    """`source`, the fragment stage of a surface light soaks into, drawing that light and what it is
    spread by into `SOAKED_LIGHT_OUTPUTS`, beside the light it returns and, `telling_what_it_mirrors`, that
    it is as near as its surface: most of its light comes from inside it, which its own light leaves out."""
    if telling_what_it_mirrors:
        told, nothing_mirrored, first = (
            "    float4 shown_as_it_arrives : SV_Target1;\n", "    result.shown_as_it_arrives = float4(0.0, 0.0, 0.0, 1.0);\n", 2
        )
    else:
        told, nothing_mirrored, first = "", "", 1
    return f"""{renamed_entry_point(source, "light_drawn")}
struct DrawnWithSoakedLight {{
    float4 light : SV_Target0;
{told}    float4 soaked : SV_Target{first};
    float4 place : SV_Target{first + 1};
}};

// How far each color of light travels from where it goes in, for a material's `radius` and the color
// `a` it comes back in: Christensen and Burley's `d`, for light that lands from every way.
float3 distance_traveled(float3 radius, float3 a) {{
    float3 paler = a - 0.8;
    return max(radius, 0.0) / (1.9 - a + 3.5 * paler * paler);
}}

DrawnWithSoakedLight main(VertexToFragment fragment) {{
    DrawnWithSoakedLight result;
    result.light = light_drawn(fragment);
{nothing_mirrored}    float3 color = saturate({SOAKED_COLOR});
    float3 distance = distance_traveled({SOAKED_RADIUS}, color);
    // A color that stays where it lands still tells the others' share of its distance.
    float farthest = max(distance.r, max(distance.g, distance.b));
    float red = f16tof32(f32tof16(min(max(distance.r, 1e-3 * farthest), {HDR_BRIGHTEST!r})));
    float3 share = saturate({SOAKED_SHARE});
    // Under what the color's target tells from none, light that soaks in stays where it landed, as does
    // light that travels no distance: what lies beside takes none of it and gives none.
    if (red <= 0.0 || max(share.r, max(share.g, share.b)) < 1e-4) {{
        result.light.rgb = min(result.light.rgb + max({SOAKED_LIGHT}, 0.0) * color * fragment.tint, {HDR_BRIGHTEST!r});
        result.soaked = result.place = float4(0.0, 0.0, 0.0, 0.0);
        return result;
    }}
    result.light.rgb = min(result.light.rgb, {BRIGHTEST_OF_EACH!r});
    result.soaked = float4(min(max({SOAKED_LIGHT}, 0.0) / max(share, 1e-4), {BRIGHTEST_OF_EACH!r}), red);
    uint3 colored = uint3(round(255.0 * sqrt(saturate(color * fragment.tint * share))));
    result.place = float4(fragment.camera_depth, distance.gb / red, float(colored.r | colored.g << 8 | colored.b << 16));
    return result;
}}
"""


_LIGHT_BINDING, _PLACE_BINDING = "soaked_light_drawn", "soaked_place"

#: `float4 jitter, origin_x, origin_y, direction, direction_x, direction_y;`: how much farther along than
#: the picture's center each pixel's ray starts for a step of 1 along clip x and y, and the way it runs
#: for a unit of depth there and for such a step. `jitter.x` is 1 more than which frame of the
#: anti-aliasing's jitter this one is, 0 where it is not anti-aliased.
SPREAD_PUSH_CONSTANT_FORMAT = "<24f"

#: How many pixels each pass reads at most to each side, and how many times as far as a color travels
#: it looks: less than a fiftieth of the light comes out farther.
MOST_READ_TO_A_SIDE = 12
REACH = 8.0

_SPREAD_SLANG = f"""
struct Rays {{
    float4 jitter;
    float4 origin_x;
    float4 origin_y;
    float4 direction;
    float4 direction_x;
    float4 direction_y;
}};
[[vk::push_constant]] ConstantBuffer<Rays> rays;
[[vk::binding(0, 0)]] Sampler2D {_LIGHT_BINDING};
[[vk::binding(1, 0)]] Sampler2D {_PLACE_BINDING};

static const int MOST_READ = {MOST_READ_TO_A_SIDE};
#define march_offset_phase (rays.jitter.x - 1.0)
{MARCH_OFFSET_SLANG}
// From where the ray at the picture's center starts: a float loses a pixel's width far from a scene's origin.
float3 point_at(int2 pixel, float2 size, float4 place) {{
    float2 at = (float2(pixel) + 0.5) / size * 2.0 - 1.0;
    float3 starts = at.x * rays.origin_x.xyz + at.y * rays.origin_y.xyz;
    float3 runs = rays.direction.xyz + at.x * rays.direction_x.xyz + at.y * rays.direction_y.xyz;
    return starts + place.x * runs;
}}

// The share of the light that comes out farther than `x` from a line it went in along, to one side of
// it, where each color travels `d`. Across a line the profile (e^(-r/d) + e^(-r/3d)) / (8 pi d r) comes
// to (K0(x/d) + K0(x/3d)) / (4 pi d), and what is left of K0 past u is fitted here to 2e-4.
float3 left_of_k0_past(float3 u, float3 e_to_minus_u) {{
    float3 s = sqrt(u);
    return e_to_minus_u * (1.0 + 7.51636 * s + 5.1201 * u) / (1.0 + 7.54869 * s + 9.10951 * u + 6.34699 * u * s);
}}
float3 comes_out_past(float x, float3 d) {{
    float3 u = x / (3.0 * max(d, 1e-6 * max(d.r, max(d.g, d.b))));
    float3 e = exp(-u);
    return 0.25 * left_of_k0_past(3.0 * u, e * e * e) + 0.75 * left_of_k0_past(u, e);
}}

// The light `pixel` shows of what soaked in along `step` to both sides of it, and in alpha how far red
// travels there; none where nothing soaks in.
float4 spread_along(int2 pixel, int2 step) {{
    float4 own = {_LIGHT_BINDING}.Load(int3(pixel, 0));
    if (own.a <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    uint width, height;
    {_LIGHT_BINDING}.GetDimensions(width, height);
    int2 size = int2(width, height);
    float4 place = {_PLACE_BINDING}.Load(int3(pixel, 0));
    float3 d = own.a * float3(1.0, place.yz);
    float3 here = point_at(pixel, float2(size), place);
    float a_pixel = length(point_at(pixel + step, float2(size), place) - here);
    float reach = {REACH!r} * max(d.r, max(d.g, d.b)) / max(a_pixel, 1e-20);
    // Light that stays within its pixel.
    if (reach < 1.0) return own;
    int reads = int(min(ceil(reach), float(MOST_READ)));
    // Neighbors read between each other's reads, so one bright sliver is not seen again at each of them.
    float sooner = rays.jitter.x > 0.0 ? march_offset(float2(pixel)) : 0.0;
    float3 light = float3(0.0, 0.0, 0.0);
    float3 weights = float3(0.0, 0.0, 0.0);
    for (int side = -1; side <= 1; side += 2) {{
        float3 before = here;
        float walked = 0.0;
        float3 read = own.rgb;
        // What comes out past the near end of the stretch `read` stands for.
        float3 past_its_start = float3(1.0, 1.0, 1.0);
        int offset = 0;
        float stretch = a_pixel;
        for (int i = 1; i <= reads; i++) {{
            // Closer together near the pixel, where most of the light comes from.
            float share = (float(i) - sooner) / float(reads);
            offset = max(offset + 1, int(round(reach * share * share)));
            int2 at = pixel + side * offset * step;
            float4 beside = float4(0.0, 0.0, 0.0, 0.0);
            if (all(at >= 0) && all(at < size)) beside = {_LIGHT_BINDING}.Load(int3(at, 0));
            if (beside.a <= 0.0) break;
            float3 there = point_at(at, float2(size), {_PLACE_BINDING}.Load(int3(at, 0)));
            float farther = walked + length(there - before);
            float3 past_its_end = comes_out_past(0.5 * (walked + farther), d);
            light += read * (past_its_start - past_its_end);
            weights += past_its_start - past_its_end;
            past_its_start = past_its_end;
            read = beside.rgb;
            before = there;
            stretch = farther - walked;
            walked = farther;
        }}
        // What comes from past the last one read, off the surface or too far, is made up by the rest.
        float3 past_all = comes_out_past(walked + 0.5 * stretch, d);
        light += read * max(past_its_start - past_all, 0.0);
        weights += max(past_its_start - past_all, 0.0);
    }}
    return float4(light / weights, own.a);
}}
"""

ALONG_ROWS_FRAGMENT_SLANG = f"""{_SPREAD_SLANG}
float4 main(float4 position : SV_Position) : SV_Target {{
    return spread_along(int2(position.xy), int2(1, 0));
}}
"""

ALONG_COLUMNS_FRAGMENT_SLANG = f"""{_SPREAD_SLANG}float4 main(float4 position : SV_Position) : SV_Target {{
    int2 pixel = int2(position.xy);
    float4 light = spread_along(pixel, int2(0, 1));
    if (light.a <= 0.0) discard;
    uint colored = uint({_PLACE_BINDING}.Load(int3(pixel, 0)).w);
    float3 color = float3(colored & 255u, colored >> 8 & 255u, colored >> 16) / 255.0;
    return float4(min(light.rgb * color * color, {BRIGHTEST_OF_EACH!r}), 0.0);
}}
"""

#: The light laid over the picture's, whose coverage stays.
ADDED = {
    "src_color_factor": "one",
    "dst_color_factor": "one",
    "src_alpha_factor": "zero",
    "dst_alpha_factor": "one",
}


class SoakedLight:
    """The kernels spreading the light that soaks into surfaces, asked for with the first such surface a
    Scene Render draws."""

    #: What the passes are timed under, and the flag they and the surfaces' own run under, on while the
    #: view may see one light soaks into.
    PART = "soaked light"
    FLAG = "soaked light"

    def __init__(self) -> None:
        self._requests: "list[Any]" = []

    def ready(self, gpu: Any) -> bool:
        """Whether the kernels are built, asking for them the first time. Raises `RuntimeError` where the
        engine refused one."""
        if not self._requests:
            self._requests = [
                gpu.request_graphics_kernel(
                    color_attachment_formats=[HDR_COLOR_FORMAT],
                    vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                    fragment_source=source,
                    push_constant_size=struct.calcsize(SPREAD_PUSH_CONSTANT_FORMAT),
                    label=label,
                    **blended,
                )
                for source, label, blended in (
                    (ALONG_ROWS_FRAGMENT_SLANG, "scene-render-soaked-light-along-rows", {}),
                    (ALONG_COLUMNS_FRAGMENT_SLANG, "scene-render-soaked-light-along-columns", {"color_blend": ADDED}),
                )
            ]
        for request in self._requests:
            if request.state == "refused":
                raise RuntimeError(request.refusal)
        return all(request.state == "ready" for request in self._requests)

    def passes(self, targets: Any, extent: Any, view: Any, jitter_phase: "int | None") -> "list[FramePass]":
        """The passes spreading the light that soaked into what `targets` shows through `view`, and laying
        it over their light, in the frame `jitter_phase` of the anti-aliasing's jitter, `None` without."""
        along_rows, along_columns = (request.kernel() for request in self._requests)
        rays = PerFrame(spread_push_constants(view, jitter_phase))
        place = {_PLACE_BINDING: targets[WHERE_LIGHT_SOAKED_IN]}
        across = targets[SOAKED_LIGHT_ALONG_ROWS]
        drawn = {"extent": extent, "vertex_count": 3, "push_constants": rays}
        return [
            FramePass(
                self.PART,
                along_rows,
                {**drawn, "bindings": {_LIGHT_BINDING: targets[LIGHT_SOAKED_IN], **place}, "color_targets": [across]},
                self.FLAG,
            ),
            FramePass(
                self.PART,
                along_columns,
                {
                    **drawn,
                    "bindings": {_LIGHT_BINDING: across, **place},
                    "color_targets": [targets[HDR_COLOR]],
                    "keep": [targets[HDR_COLOR]],
                },
                self.FLAG,
            ),
        ]


def spread_push_constants(view: Any, jitter_phase: "int | None") -> bytes:
    """The rays the passes find each pixel's surface along, through `view`, and the frame `jitter_phase`
    of the anti-aliasing's jitter."""
    (_, *starts), ways = rays_of(view)
    jitter = (0.0 if jitter_phase is None else 1.0 + jitter_phase, 0.0, 0.0)
    return struct.pack(SPREAD_PUSH_CONSTANT_FORMAT, *(float(number) for row in (jitter, *starts, *ways) for number in (*row, 0.0)))
