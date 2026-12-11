# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The passes Scene Render draws a picture with, submitted together: the scene's depth and
normals, its light into a 16-bit float target, and the tone map that turns that light, with the
glow bloom adds, into the 8-bit sRGB picture handed on.

A frame is a list of `FramePass`es drawn in order, so a pass is added by putting it in the list
at its place, without touching the others. Each reports the time the GPU spent on it under its
name.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from typing import Any, Sequence

import numpy

from tatolab.stream import RuntimeContextLimitedAccess

from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG

#: The light reaching the camera, linear and unscaled by exposure: values past 1 are kept for the
#: tone map to roll off.
HDR_COLOUR_FORMAT = "rgba16_float"
#: How much of each pixel is a camera card's or background's video, shown as it arrives rather
#: than tone mapped, in red, with the coverage the colour pass blends by in alpha.
SHOWN_AS_IT_ARRIVES_FORMAT = "rgba8_unorm"
#: Each pixel's surface normal in world space, facing the eye, with the roughness its reflection
#: is read by in alpha, -1 for a glowing surface, for the passes that shade from the scene's shape.
NORMALS_FORMAT = "rgba16_float"
#: The part of each pixel's light its surface scatters the same every way it is seen from, its
#: highlights left out, premultiplied by coverage as the light is: what a pass reading the frame
#: before takes as the light that surface sends any way, as a reflection or a bounce does.
SCATTERED_LIGHT_FORMAT = "rgba16_float"
#: A camera card's video taken back through the inverse of the view the scene-linear picture is
#: shown through: light, premultiplied by coverage as the picture it was read from.
CARD_LIGHT_FORMAT = "rgba16_float"
#: Drawn by one pass and read by a later one.
DRAWN_AND_READ_USAGE = ["render_attachment", "texture_binding"]

#: The bindings the tone map reads the light, the share of it shown as it arrives, bloom's glow,
#: the set's light around each pixel for the light wrap, and the dome's image behind the scene
#: through.
HDR_COLOUR_BINDING = "hdr_colour"
SHOWN_AS_IT_ARRIVES_BINDING = "shown_as_it_arrives"
BLOOM_BINDING = "bloom"
LIGHT_WRAP_BINDING = "light_wrap"
BACKDROP_BINDING = "backdrop"
#: The binding the scene-linear tone map reads a camera card's light through, taken back through
#: the view; the SDR tone map declares none.
CARD_LIGHT_BINDING = "card_light"

#: `float exposure; float bloom_strength; float light_wrap_strength; float card_through_the_view;
#: float4 backdrop_radiance; float4 ray[3];`, little-endian: the backdrop's radiance in rgb, and
#: the way a pixel's ray runs at the picture's centre and for a step of 1 along clip x and along
#: clip y, each in xyz.
TONE_MAP_PUSH_CONSTANT_FORMAT = "<20f"
#: The brightest a 16-bit float holds, short of its largest: brighter light is drawn as this.
HDR_BRIGHTEST = 60000.0

#: The largest finite 32-bit float.
FLOAT32_LARGEST = float(numpy.finfo(numpy.float32).max)

#: The tone map: the dome's image laid behind what the colour pass left uncovered, seen along each
#: pixel's ray, then exposure, with bloom's glow added by its strength, then the Khronos PBR Neutral curve, which leaves colours up to 0.76
#: as they are and rolls brighter ones off towards white, keeping their hue, then sRGB encoding.
#: Video is shown as it arrives, with the set's light around it, tone mapped, screened over its
#: edge by the light wrap's strength. Colour is unpremultiplied around the curve, so an edge the
#: colour pass blended over transparent black keeps its coverage.
TONE_MAP_FRAGMENT_SLANG = f"""
struct ToneMapPushConstants {{
    float exposure;
    float bloom_strength;
    float light_wrap_strength;
    float card_through_the_view;
    float4 backdrop_radiance;
    float4 ray[3];
}};
[[vk::push_constant]] ConstantBuffer<ToneMapPushConstants> tone_map;

[[vk::binding(0, 0)]] Sampler2D {HDR_COLOUR_BINDING};
[[vk::binding(1, 0)]] Sampler2D {SHOWN_AS_IT_ARRIVES_BINDING};
[[vk::binding(2, 0)]] Sampler2D {BLOOM_BINDING};
[[vk::binding(3, 0)]] Sampler2D {LIGHT_WRAP_BINDING};
[[vk::binding(4, 0)]] SamplerCube {BACKDROP_BINDING};

// Whether the picture is handed on scene-linear, for an output transform to take to a display:
// then the curve and the encoding leave the light as it is.
static const bool SCENE_LINEAR = THE_SCENE_LINEAR;

THE_CARD_LIGHT_READ

float3 pbr_neutral(float3 colour) {{
    if (SCENE_LINEAR) return colour;
    const float start_compression = 0.8 - 0.04;
    const float desaturation = 0.15;
    float darkest = min(colour.r, min(colour.g, colour.b));
    float offset = darkest < 0.08 ? darkest - 6.25 * darkest * darkest : 0.04;
    colour -= offset;
    float peak = max(colour.r, max(colour.g, colour.b));
    if (peak < start_compression) return colour;
    const float d = 1.0 - start_compression;
    float new_peak = 1.0 - d * d / (peak + d - start_compression);
    colour *= new_peak / peak;
    float g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return lerp(colour, float3(new_peak, new_peak, new_peak), g);
}}

float linear_to_srgb(float c) {{
    // Light past what Rec.709 holds is kept as the negative channel it is: a card's saturated
    // video taken back through the view needs it to come out of the view as it arrived. The
    // set's light is never negative.
    if (SCENE_LINEAR) return c;
    c = saturate(c);
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int3 at = int3(int2(position.xy), 0);
    float4 light = {HDR_COLOUR_BINDING}.Load(at);
    float coverage = light.a;
    uint picture_width, picture_height;
    {HDR_COLOUR_BINDING}.GetDimensions(picture_width, picture_height);
    float2 uv = position.xy / float2(float(picture_width), float(picture_height));
    if (coverage < 1.0 && any(tone_map.backdrop_radiance.rgb > 0.0)) {{
        // The dome's image along this pixel's ray, behind what the colour pass drew over it.
        float2 across = uv * 2.0 - 1.0;
        float3 ray = normalize(tone_map.ray[0].xyz + across.x * tone_map.ray[1].xyz + across.y * tone_map.ray[2].xyz);
        float3 behind = {BACKDROP_BINDING}.SampleLevel(ray, 0.0).rgb * tone_map.backdrop_radiance.rgb;
        light = float4(light.rgb + min(behind, {HDR_BRIGHTEST}) * (1.0 - coverage), 1.0);
        coverage = 1.0;
    }}
    // Bloom's glow, already exposed, premultiplied as the light is; none at a strength of 0.
    float3 glow = float3(0.0, 0.0, 0.0);
    if (tone_map.bloom_strength > 0.0) {{
        glow = min(max({BLOOM_BINDING}.SampleLevel(uv, 0).rgb, 0.0) * tone_map.bloom_strength, {HDR_BRIGHTEST});
    }}
    if (coverage <= 0.0) {{
        // Over transparent black, a glow, or clear glass's reflection, is drawn as much as it
        // shows, as light over nothing.
        float3 alone = pbr_neutral(min(max(light.rgb * tone_map.exposure, 0.0) + glow, {HDR_BRIGHTEST}));
        float shows = saturate(max(alone.r, max(alone.g, alone.b)));
        if (shows <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
        alone /= shows;
        return float4(linear_to_srgb(alone.r) * shows, linear_to_srgb(alone.g) * shows,
                      linear_to_srgb(alone.b) * shows, shows);
    }}
    glow /= coverage;
    float3 straight = light.rgb / coverage;
    float shown_as_it_arrives = saturate({SHOWN_AS_IT_ARRIVES_BINDING}.Load(at).r / coverage);
    float3 exposed = min(max(straight * tone_map.exposure + glow, 0.0), {HDR_BRIGHTEST});
    float3 video = straight + glow;
    if (tone_map.light_wrap_strength > 0.0 && shown_as_it_arrives > 0.0) {{
        // The set's light around the pixel, its video left out, already weighed by how much of
        // the set lies around it: nothing inside the card, most along its edge.
        float3 spilled = {LIGHT_WRAP_BINDING}.SampleLevel(uv, 0).rgb * tone_map.light_wrap_strength;
        float3 wrap = saturate(pbr_neutral(min(max(spilled * tone_map.exposure, 0.0), {HDR_BRIGHTEST})));
        video = video + wrap - saturate(video) * wrap;
    }}
    float3 mapped = lerp(pbr_neutral(exposed), video, shown_as_it_arrives);
    if (SCENE_LINEAR && tone_map.card_through_the_view > 0.0 && shown_as_it_arrives > 0.0) {{
        // The pixel as Scene Render's own picture shows it, taken back through the inverse of
        // the view this picture is shown through: whole, with the set behind a soft edge and the
        // light wrap over it, so the view gives back exactly what that picture shows.
        float4 card = card_light_at(at);
        if (card.a > 0.0) mapped = card.rgb / card.a;
    }}
    return float4(linear_to_srgb(mapped.r) * coverage, linear_to_srgb(mapped.g) * coverage,
                  linear_to_srgb(mapped.b) * coverage, coverage);
}}
"""


@dataclass(frozen=True)
class Backdrop:
    """The dome's image the tone map lays behind the scene: its cube, the radiance it is scaled
    by, none where there is no image, and the way a pixel's ray runs at the picture's centre and
    for a step of 1 along clip x and along clip y."""

    cube: Any
    radiance: "tuple[float, float, float]"
    rays: "tuple[tuple[float, float, float], ...]"


def backdrop_push_constants(backdrop: "Backdrop | None") -> "list[float]":
    """The tone map's `backdrop_radiance` and `ray` for `backdrop`: no radiance where it is
    `None`, so nothing is laid behind."""
    if backdrop is None:
        return [0.0] * 16
    radiance = [min(max(channel, 0.0), HDR_BRIGHTEST) for channel in backdrop.radiance]
    return [*radiance, 0.0, *(number for ray in backdrop.rays for number in (*ray, 0.0))]


def tone_map_push_constants(
    exposure: float,
    bloom_strength: float = 0.0,
    light_wrap_strength: float = 0.0,
    backdrop: "Backdrop | None" = None,
    card_through_the_view: bool = False,
) -> bytes:
    """The block the tone map reads: `exposure`, `bloom_strength` and `light_wrap_strength`,
    each the brightest a 32-bit float holds where it is larger, what lays `backdrop` behind the
    scene, and whether the scene-linear tone map reads a card's light taken through the view."""
    return struct.pack(
        TONE_MAP_PUSH_CONSTANT_FORMAT,
        *(min(max(value, 0.0), FLOAT32_LARGEST) for value in (exposure, bloom_strength, light_wrap_strength)),
        1.0 if card_through_the_view else 0.0,
        *backdrop_push_constants(backdrop),
    )


#: The scene-linear tone map's read of a card's light taken through the view, at binding 5.
_SCENE_LINEAR_CARD_LIGHT_READ = f"""
[[vk::binding(5, 0)]] Sampler2D {CARD_LIGHT_BINDING};
float4 card_light_at(int3 at) {{ return {CARD_LIGHT_BINDING}.Load(at); }}
"""
#: The SDR tone map's, which shows a card's video as it arrives and reads none.
_NO_CARD_LIGHT_READ = """
float4 card_light_at(int3 at) { return float4(0.0, 0.0, 0.0, 0.0); }
"""


def create_tone_map_kernel(gpu: Any, output_format: str, scene_linear: bool = False) -> Any:
    """The tone map's kernel, drawing into a target of `output_format`; `scene_linear`, the pass
    laying in the backdrop, glow and light wrap alike but handing the light on as it is, neither
    tone mapped nor encoded, for a float target."""
    return gpu.create_graphics_kernel(
        color_attachment_formats=[output_format],
        vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
        fragment_source=TONE_MAP_FRAGMENT_SLANG.replace("THE_SCENE_LINEAR", "true" if scene_linear else "false")
        .replace("THE_CARD_LIGHT_READ", _SCENE_LINEAR_CARD_LIGHT_READ if scene_linear else _NO_CARD_LIGHT_READ),
        push_constant_size=struct.calcsize(TONE_MAP_PUSH_CONSTANT_FORMAT),
        label="scene-render-scene-linear" if scene_linear else "scene-render-tone-map",
    )


@dataclass(frozen=True)
class FramePass:
    """One pass of a frame: the timing it reports under, its kernel, and what it draws with,
    as `GraphicsDrawBatch.draw` takes it after the kernel."""

    name: str
    kernel: Any
    arguments: "dict[str, Any]"


def tone_map_pass(
    kernel: Any,
    light: "PassTargets",
    picture: Any,
    extent: "tuple[int, int]",
    exposure: float,
    finished: "tuple[Any, Any, float, Any, float]",
    backdrop: Backdrop,
) -> FramePass:
    """The pass tone mapping the light the colour pass drew into `light` into `picture`, as
    `finished` holds it: the light after anti-aliasing, or the colour pass's own, bloom's glow
    and the strength it is added by, and the set's light around each pixel and the strength the
    light wrap screens it over a card's edge by, with `backdrop` laid behind what it leaves
    uncovered."""
    finished_light, glow, bloom_strength, around, light_wrap_strength = finished
    return FramePass(
        "tone map",
        kernel,
        {
            "bindings": {
                HDR_COLOUR_BINDING: finished_light,
                SHOWN_AS_IT_ARRIVES_BINDING: light[SHOWN_AS_IT_ARRIVES],
                BLOOM_BINDING: glow,
                LIGHT_WRAP_BINDING: around,
                BACKDROP_BINDING: backdrop.cube,
            },
            "color_targets": [picture],
            "extent": extent,
            "vertex_count": 3,
            "push_constants": tone_map_push_constants(exposure, bloom_strength, light_wrap_strength, backdrop),
        },
    )



def scene_linear_tone_map_pass(kernel: Any, tone_mapped: FramePass, picture: Any, card_light: Any) -> FramePass:
    """The scene-linear picture's pass into `picture`, drawn as `tone_mapped` draws Scene
    Render's own picture: with a card's video read from `card_light`, the video taken through
    the inverse of the view, where it is drawn this frame, or decoded to light where it is
    `None`."""
    arguments = tone_mapped.arguments
    values = list(struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, arguments["push_constants"]))
    values[3] = 0.0 if card_light is None else 1.0
    return FramePass(
        "tone map",
        kernel,
        {
            **arguments,
            "bindings": {
                **arguments["bindings"],
                # Bound either way; read only when a card's light is drawn this frame.
                CARD_LIGHT_BINDING: arguments["bindings"][HDR_COLOUR_BINDING] if card_light is None else card_light,
            },
            "color_targets": [picture],
            "push_constants": struct.pack(TONE_MAP_PUSH_CONSTANT_FORMAT, *values),
        },
    )


def draw_the_passes(
    gpu: Any,
    passes: Sequence[FramePass],
    copies_before: "Sequence[tuple[Any, Any]]" = (),
    copies_after: "Sequence[tuple[Any, Any]]" = (),
) -> "list[tuple[str, float]]":
    """Draw `passes` in order as one submission, with each `(source, destination)` of
    `copies_before` copied ahead of them and of `copies_after` after them, handing back how long
    the GPU spent on each pass, by its name; nothing where the GPU's queue writes no timestamps."""
    with gpu.graphics_draw_batch() as frame:
        for source, destination in copies_before:
            frame.copy_before_the_draws(source, destination)
        for each in passes:
            frame.draw(each.kernel, **each.arguments)
        for source, destination in copies_after:
            frame.copy_after_the_draws(source, destination)
    times = frame.gpu_time_of_each_draw_ms
    if times is None:
        return []
    return [(each.name, milliseconds) for each, milliseconds in zip(passes, times)]


def report_the_passes(ctx: RuntimeContextLimitedAccess, timed: "list[tuple[str, float]]") -> None:
    """Report each pass's GPU time as a timing under its name, the times of passes of one name
    added together."""
    totals: "dict[str, float]" = {}
    for name, milliseconds in timed:
        totals[name] = totals.get(name, 0.0) + milliseconds
    for name, milliseconds in totals.items():
        ctx.report_timing(name, milliseconds)


#: The names `PassTargets` holds its textures under.
DEPTH_ATTACHMENT = "depth attachment"
NEARNESS = "nearness"
NORMALS = "normals"
HDR_COLOUR = "hdr colour"
SCATTERED_LIGHT = "scattered light"
SHOWN_AS_IT_ARRIVES = "shown as it arrives"
CARD_LIGHT = "card light"


class PassTargets:
    """The textures a picture's passes draw into, all at one size and acquired together, each
    under its name in `kinds` with its format and usage."""

    def __init__(self, kinds: "dict[str, tuple[str, list[str]]]") -> None:
        self.kinds = kinds
        self.held: "dict[str, Any]" = {}

    def __getitem__(self, name: str) -> Any:
        return self.held[name]

    @property
    def size(self) -> "tuple[int, int] | None":
        """The size held at; `None` while it holds none."""
        for texture in self.held.values():
            return texture.width, texture.height
        return None

    def fit(self, gpu: Any, width: int, height: int) -> None:
        """Hold every texture at `width` x `height`, acquired anew only where the size changed.
        Raises `RuntimeError` when the GPU refuses one, still holding what it held."""
        if self.size == (width, height):
            return
        acquired: "dict[str, Any]" = {}
        try:
            for name, (texture_format, usage) in self.kinds.items():
                acquired[name] = gpu.acquire_texture(width, height, texture_format, usage)
        except BaseException:
            for texture in acquired.values():
                texture.close()
            raise
        self.close()
        self.held = acquired

    def close(self) -> None:
        for texture in self.held.values():
            texture.close()
        self.held = {}
