# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's finish of the stage camera's picture: temporal anti-aliasing and bloom, drawn
between the color pass and the tone map.

Anti-aliasing moves the color pass's picture by a different fraction of a pixel each frame,
along the Halton (2, 3) sequence, and blends each frame into the picture kept from the frames
before, found where the camera saw the same point a frame earlier from the depth and normals
pass's depth. What the frames before hold is first clipped to the spread of the colors around
the pixel this frame, so a surface that moved leaves no trail, and blended by brightness so a
bright pixel does not flicker. This is the method Karis lays out ("High Quality Temporal
Supersampling", 2014), with the variance clipping of Salvi ("An Excursion in Temporal
Supersampling", 2016) and the five-tap Catmull-Rom read of the history Jimenez's SMAA T2x uses.
A camera card's or background's video takes nothing from the frames before, since it is live and
the camera's motion says nothing of how it moves. The set's light and the video are anti-aliased
apart, each clipped against its own frames before and blended with the same weights, so the video
taken out of the finished light leaves the set's light alone.

Bloom halves the light the camera sees down four times and adds each level back up the chain,
blurring each with a tent as it goes up, as Jimenez lays out ("Next Generation Post Processing in
Call of Duty: Advanced Warfare", 2014) and Filament draws it. Only the light brighter than the
threshold, after exposure, goes down the chain, its first level averaged by brightness so a
single bright pixel does not shimmer, so a camera card's video, shown as it arrives at no more
than white, glows only where it is brighter than that. The tone map adds the chain's top level,
by the strength, to the light it maps.
"""

from __future__ import annotations

import struct
from typing import Any

import numpy

from tatolab.stream import log

from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    FLOAT32_LARGEST,
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    NEARNESS,
    SHOWN_AS_IT_ARRIVES,
    VIDEO_LIGHT,
    VIDEO_LIGHT_FORMAT,
    FinishedLight,
    FramePass,
    PassTargets,
)
from .scene_render_occlusion import rays_of

#: The bindings the anti-aliasing reads this frame's light, the frames before, this frame's
#: depth, its share shown as it arrives, its video's light and the frames before's video through.
FINISH_LIGHT_BINDING = "finish_light"
FINISH_HISTORY_BINDING = "finish_history"
FINISH_NEARNESS_BINDING = "finish_nearness"
FINISH_SHOWN_BINDING = "finish_shown"
FINISH_VIDEO_BINDING = "finish_video"
FINISH_VIDEO_HISTORY_BINDING = "finish_video_history"
#: The bindings the bloom chain reads through: a level going down, and going up the level below
#: and the one it adds to.
BLOOM_SOURCE_BINDING = "bloom_source"
BLOOM_LOWER_BINDING = "bloom_lower"
BLOOM_HERE_BINDING = "bloom_here"

#: How many times bloom halves the picture.
BLOOM_LEVELS = 4
#: How many frames the jitter runs through before it repeats.
JITTER_PHASES = 8
#: The share of this frame's light in each anti-aliased pixel, where the frames before are kept.
CURRENT_SHARE = 0.1
#: How many times wider than the spread of the colors around a pixel the frames before may
#: stray from them where the point drawn there has not moved.
STILL_WIDENING = 2.0

#: The names the anti-aliasing's `PassTargets` hold its pictures under, the light's two and the
#: video's two, its share in alpha: one of each pair is drawn into each frame while the other,
#: drawn the frame before, is read.
HISTORY_TARGETS = {
    "history 0": (HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE),
    "history 1": (HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE),
    "video history 0": (VIDEO_LIGHT_FORMAT, DRAWN_AND_READ_USAGE),
    "video history 1": (VIDEO_LIGHT_FORMAT, DRAWN_AND_READ_USAGE),
}
#: The name the finished light of a frame that is not anti-aliased is kept under, copied in after
#: its passes, for a pass of the next frame to read as the anti-aliasing's history is read.
LIGHT_KEPT = "light kept"
LIGHT_KEPT_TARGETS = {LIGHT_KEPT: (HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE)}

#: `float4 at, at_x, at_y, along, along_x, along_y, settings, jitter;`: where the point drawn at a
#: pixel lands in the frame before's clip space, `at + depth * along`, each affine in the pixel's
#: place on the picture from -1 to 1, with the near and far depths, the share kept from the frames
#: before (0 to take none) and the exposure in `settings`, and this frame's jitter in pixels in
#: the first two numbers of `jitter`.
ANTI_ALIASING_PUSH_CONSTANT_FORMAT = "<32f"
#: `float exposure; float threshold;`.
BLOOM_PUSH_CONSTANT_FORMAT = "<2f"


def within_float32(number: float) -> float:
    """`number`, at least 0 and at most the largest 32-bit float, as a push constant holds it."""
    return min(max(number, 0.0), FLOAT32_LARGEST)


def halton(index: int, base: int) -> float:
    """The `index`th number, from 1, of the Halton sequence in `base`, between 0 and 1."""
    result, fraction = 0.0, 1.0
    while index > 0:
        fraction /= base
        result += fraction * (index % base)
        index //= base
    return result


def jitter_of(frame: int) -> "tuple[float, float]":
    """How far frame number `frame` moves the picture, in pixels across and down, each between
    -0.5 and 0.5."""
    phase = frame % JITTER_PHASES + 1
    return halton(phase, 2) - 0.5, halton(phase, 3) - 0.5


def jittered(view: Any, extent: "tuple[int, int]", jitter: "tuple[float, float]") -> Any:
    """`view`, as `DrawingTextures.view` hands it back, with the picture `extent` pixels moved by
    `jitter` pixels."""
    clip_columns, *rest = view
    columns = numpy.array(clip_columns, numpy.float64).reshape(4, 4)
    columns[0] += 2.0 * jitter[0] / extent[0] * columns[3]
    columns[1] += 2.0 * jitter[1] / extent[1] * columns[3]
    return (columns.reshape(16).tolist(), *rest)


def anti_aliasing_push_constants(
    view: Any, before: Any, kept_share: float, exposure: float, jitter: "tuple[float, float]"
) -> bytes:
    """The block the anti-aliasing reads for a picture drawn through `view`, moved by `jitter`,
    after one drawn through `before`, keeping `kept_share` of the frames before."""
    origins, directions = rays_of(view)
    clip_before = numpy.array(before[0], numpy.float64).reshape(4, 4)

    def landed(point: "numpy.ndarray", w: float) -> "list[float]":
        return list(clip_before @ numpy.append(point, w))

    _, _, _, near, far, _ = view
    numbers = landed(origins[0], 1.0) + landed(origins[1], 0.0) + landed(origins[2], 0.0)
    numbers += landed(directions[0], 0.0) + landed(directions[1], 0.0) + landed(directions[2], 0.0)
    numbers += [near, far, kept_share, within_float32(exposure), jitter[0], jitter[1], 0.0, 0.0]
    return struct.pack(ANTI_ALIASING_PUSH_CONSTANT_FORMAT, *numbers)


#: The anti-aliasing's blend of this frame into the frames before.
ANTI_ALIASING_FRAGMENT_SLANG = f"""
struct Reprojection {{
    float4 at;
    float4 at_x;
    float4 at_y;
    float4 along;
    float4 along_x;
    float4 along_y;
    float4 settings;
    float4 jitter;
}};
[[vk::push_constant]] ConstantBuffer<Reprojection> before;

static const float STILL_WIDENING = {STILL_WIDENING};

[[vk::binding(0, 0)]] Sampler2D {FINISH_LIGHT_BINDING};
[[vk::binding(1, 0)]] Sampler2D {FINISH_HISTORY_BINDING};
[[vk::binding(2, 0)]] Sampler2D {FINISH_NEARNESS_BINDING};
[[vk::binding(3, 0)]] Sampler2D {FINISH_SHOWN_BINDING};
[[vk::binding(4, 0)]] Sampler2D {FINISH_VIDEO_BINDING};
[[vk::binding(5, 0)]] Sampler2D {FINISH_VIDEO_HISTORY_BINDING};

float3 to_ycocg(float3 c) {{
    return float3(0.25 * c.r + 0.5 * c.g + 0.25 * c.b, 0.5 * c.r - 0.5 * c.b,
                  -0.25 * c.r + 0.5 * c.g - 0.25 * c.b);
}}

float3 from_ycocg(float3 c) {{
    float t = c.x - c.z;
    return float3(t + c.y, c.x + c.z, t - c.y);
}}

// The frames before at `uv`, read through a Catmull-Rom filter in five bilinear reads, so the
// history stays sharp as it is read again each frame.
float4 history_at(Sampler2D history, float2 uv, float2 size) {{
    float2 position = uv * size;
    float2 center = floor(position - 0.5) + 0.5;
    float2 f = position - center;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    float2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2;
    float2 at0 = (center - 1.0) / size;
    float2 at3 = (center + 2.0) / size;
    float2 at12 = (center + w2 / w12) / size;
    float4 sum = history.SampleLevel(float2(at12.x, at0.y), 0) * (w12.x * w0.y)
        + history.SampleLevel(float2(at0.x, at12.y), 0) * (w0.x * w12.y)
        + history.SampleLevel(at12, 0) * (w12.x * w12.y)
        + history.SampleLevel(float2(at3.x, at12.y), 0) * (w3.x * w12.y)
        + history.SampleLevel(float2(at12.x, at3.y), 0) * (w12.x * w3.y);
    float weight = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return max(sum / weight, 0.0);
}}

float brightness(float3 c) {{
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}}

// The light drawn at a pixel taken apart: the set's light, with the share of the pixel the set
// covers in alpha, and a camera card's video, with its share in alpha, which add up to the light.
struct SetAndVideo {{
    float4 set;
    float4 video;
}};

SetAndVideo taken_apart(float4 light, float4 video) {{
    SetAndVideo apart;
    apart.video = max(video, 0.0);
    apart.set = max(light - apart.video, 0.0);
    return apart;
}}

// The light drawn at `at` taken apart, where `video_share` of it is a card's video: none read
// where no card is drawn around the pixel, which is most of a picture.
SetAndVideo drawn_at(int2 at, float video_share, bool any_video_around) {{
    float4 video = any_video_around
        ? float4({FINISH_VIDEO_BINDING}.Load(int3(at, 0)).rgb, video_share)
        : float4(0.0, 0.0, 0.0, 0.0);
    return taken_apart({FINISH_LIGHT_BINDING}.Load(int3(at, 0)), video);
}}

// The spread of one picture's colors around a pixel, which its history is clipped to.
struct Spread {{
    float4 sum;
    float4 squares;
    float4 lowest;
    float4 highest;
}};

Spread no_spread() {{
    Spread spread;
    spread.sum = 0.0;
    spread.squares = 0.0;
    spread.lowest = float4(1e30, 1e30, 1e30, 1e30);
    spread.highest = float4(-1e30, -1e30, -1e30, -1e30);
    return spread;
}}

void spread_over(inout Spread spread, float4 there) {{
    float4 seen = float4(to_ycocg(there.rgb), there.a);
    spread.sum += seen;
    spread.squares += seen * seen;
    spread.lowest = min(spread.lowest, seen);
    spread.highest = max(spread.highest, seen);
}}

// `kept` clipped to `spread`, as far from its mean as `widening` times the spread of the colors
// around the pixel allows, and never past the darkest and brightest around it: the Catmull-Rom
// read rings past a sharp edge, and that ring would otherwise be kept as a dark fringe along the
// edge as it moves.
float4 clipped(float4 kept, Spread spread, float widening) {{
    float4 mean = spread.sum / 9.0;
    float4 deviation = sqrt(max(spread.squares / 9.0 - mean * mean, 0.0));
    float4 seen_kept = float4(to_ycocg(kept.rgb), kept.a);
    float4 apart = seen_kept - mean;
    float4 units = abs(apart / max(deviation * widening, 1e-5));
    float most = max(max(units.x, units.y), max(units.z, units.w));
    if (most > 1.0) seen_kept = mean + apart / most;
    seen_kept = clamp(seen_kept, spread.lowest, spread.highest);
    return float4(from_ycocg(seen_kept.xyz), seen_kept.w);
}}

struct Finished {{
    float4 light : SV_Target0;
    float4 video : SV_Target1;
}};

Finished finished(SetAndVideo apart) {{
    Finished result;
    result.light = apart.set + apart.video;
    result.video = apart.video;
    return result;
}}

// The set's light and a card's video are each anti-aliased against their own frames before, with
// the same weights, so the video taken out of the finished light leaves the set's light alone.
Finished main(float4 position : SV_Position) {{
    int2 pixel = int2(position.xy);
    uint width, height;
    {FINISH_LIGHT_BINDING}.GetDimensions(width, height);
    float2 size = float2(float(width), float(height));
    // The share of each pixel around this one that is a card's video, and whether any is.
    float video_share_around[9];
    bool any_video_around = false;
    for (int around = 0; around < 9; around++) {{
        int2 at = clamp(pixel + int2(around % 3 - 1, around / 3 - 1), int2(0, 0), int2(width, height) - 1);
        video_share_around[around] = saturate({FINISH_SHOWN_BINDING}.Load(int3(at, 0)).r);
        any_video_around = any_video_around || video_share_around[around] > 0.0;
    }}
    SetAndVideo here = drawn_at(pixel, video_share_around[4], any_video_around);
    float kept_share = before.settings.z;
    if (kept_share <= 0.0) return finished(here);
    float exposure = before.settings.w;
    // The spread of the colors around the pixel this frame, the history is clipped to; and this
    // frame's light at the pixel's own center, its neighbors each weighed by how near the point
    // it drew, moved by the jitter, lies to that center, as a Blackman-Harris filter fitted by a
    // Gaussian weighs it, and by its brightness, so a bright edge is smoothed as it is seen.
    Spread set_spread = no_spread();
    Spread video_spread = no_spread();
    SetAndVideo filtered;
    filtered.set = 0.0;
    filtered.video = 0.0;
    float filtered_weight = 0.0;
    for (int y = -1; y <= 1; y++) {{
        for (int x = -1; x <= 1; x++) {{
            int2 at = clamp(pixel + int2(x, y), int2(0, 0), int2(width, height) - 1);
            SetAndVideo there = drawn_at(at, video_share_around[(y + 1) * 3 + x + 1], any_video_around);
            spread_over(set_spread, there.set);
            if (any_video_around) spread_over(video_spread, there.video);
            float2 apart_here = float2(float(x), float(y)) - before.jitter.xy;
            float weight = exp(-2.29 * dot(apart_here, apart_here))
                / (1.0 + brightness(there.set.rgb + there.video.rgb) * exposure);
            filtered.set += there.set * weight;
            filtered.video += there.video * weight;
            filtered_weight += weight;
        }}
    }}
    SetAndVideo current;
    current.set = filtered.set / max(filtered_weight, 1e-6);
    current.video = filtered.video / max(filtered_weight, 1e-6);
    // Where the point drawn here was the frame before: the far depth for the sky.
    float nearness_here = {FINISH_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    float near = before.settings.x;
    float far = before.settings.y;
    float depth = nearness_here > 0.0
        ? 1.0 / (nearness_here * (1.0 / near - 1.0 / far) + 1.0 / far)
        : far;
    float2 place = (float2(pixel) + 0.5) / size * 2.0 - 1.0;
    float4 landed = before.at + place.x * before.at_x + place.y * before.at_y
        + depth * (before.along + place.x * before.along_x + place.y * before.along_y);
    if (landed.w <= 1e-6) return finished(current);
    float2 uv = landed.xy / landed.w * 0.5 + 0.5;
    if (any(uv < 0.0) || any(uv > 1.0)) return finished(current);
    // Video the frames before left where no card is drawn around the pixel now is clipped to
    // none, so it is not read.
    float4 kept_video = any_video_around ? history_at({FINISH_VIDEO_HISTORY_BINDING}, uv, size) : 0.0;
    SetAndVideo kept = taken_apart(history_at({FINISH_HISTORY_BINDING}, uv, size), kept_video);
    // The box is widened where the point barely moved, so a gap thinner than a pixel, which the
    // jitter hits in some frames and misses in others, settles instead of flickering; it is at
    // its tightest from two pixels of motion.
    float moved = length(uv * size - (float2(pixel) + 0.5));
    float widening = lerp(STILL_WIDENING, 1.0, saturate(moved / 2.0));
    kept.set = clipped(kept.set, set_spread, widening);
    if (any_video_around) kept.video = clipped(kept.video, video_spread, widening);
    // A camera card's video, live, takes none of the frames before.
    float current_share = lerp(1.0 - kept_share, 1.0, here.video.a);
    float current_weight = current_share / (1.0 + brightness(current.set.rgb + current.video.rgb) * exposure);
    float kept_weight = (1.0 - current_share) / (1.0 + brightness(kept.set.rgb + kept.video.rgb) * exposure);
    float total_weight = max(current_weight + kept_weight, 1e-6);
    SetAndVideo blended;
    blended.set = (current.set * current_weight + kept.set * kept_weight) / total_weight;
    blended.video = (current.video * current_weight + kept.video * kept_weight) / total_weight;
    return finished(blended);
}}
"""


def bloom_down_slang(level: int) -> str:
    """A level of the bloom chain going down: thirteen bilinear reads of the level above,
    weighted as Jimenez weighs them. The first level takes the light brighter than the threshold
    after exposure, each of its five blocks of reads averaged by brightness. Each level reads
    through a binding number of its own, so its kernel compiles apart from the others': the
    engine shares one kernel between identical shaders, and a batch draws a kernel once."""
    return f"""
static const uint LEVEL = {level}u;

struct BloomSettings {{
    float exposure;
    float threshold;
}};
[[vk::push_constant]] ConstantBuffer<BloomSettings> bloom;

[[vk::binding({level}, 0)]] Sampler2D {BLOOM_SOURCE_BINDING};

float3 read(float2 uv) {{
    float3 light = {BLOOM_SOURCE_BINDING}.SampleLevel(uv, 0).rgb;
    if (LEVEL > 0u) return light;
    light = max(light * bloom.exposure, 0.0);
    float peak = max(light.r, max(light.g, light.b));
    return light * (max(peak - bloom.threshold, 0.0) / max(peak, 1e-4));
}}

float3 block(float3 a, float3 b, float3 c, float3 d) {{
    if (LEVEL > 0u) return (a + b + c + d) * 0.25;
    float wa = 1.0 / (1.0 + max(a.r, max(a.g, a.b)));
    float wb = 1.0 / (1.0 + max(b.r, max(b.g, b.b)));
    float wc = 1.0 / (1.0 + max(c.r, max(c.g, c.b)));
    float wd = 1.0 / (1.0 + max(d.r, max(d.g, d.b)));
    return (a * wa + b * wb + c * wc + d * wd) / (wa + wb + wc + wd);
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    uint width, height;
    {BLOOM_SOURCE_BINDING}.GetDimensions(width, height);
    float2 texel = 1.0 / float2(float(width), float(height));
    uint target_width = max(width / 2u, 1u);
    uint target_height = max(height / 2u, 1u);
    float2 uv = position.xy / float2(float(target_width), float(target_height));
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
    """A level of the bloom chain going up: the level below, read through a 3x3 tent, added to
    this level as it went down, each level through binding numbers of its own as going down."""
    return f"""
[[vk::binding({2 * level}, 0)]] Sampler2D {BLOOM_LOWER_BINDING};
[[vk::binding({2 * level + 1}, 0)]] Sampler2D {BLOOM_HERE_BINDING};

float4 main(float4 position : SV_Position) : SV_Target0 {{
    uint width, height;
    {BLOOM_HERE_BINDING}.GetDimensions(width, height);
    uint lower_width, lower_height;
    {BLOOM_LOWER_BINDING}.GetDimensions(lower_width, lower_height);
    float2 uv = position.xy / float2(float(width), float(height));
    float2 texel = 1.0 / float2(float(lower_width), float(lower_height));
    float3 sum = {BLOOM_LOWER_BINDING}.SampleLevel(uv, 0).rgb * 4.0;
    sum += ({BLOOM_LOWER_BINDING}.SampleLevel(uv + texel * float2(-1.0, 0.0), 0).rgb
        + {BLOOM_LOWER_BINDING}.SampleLevel(uv + texel * float2(1.0, 0.0), 0).rgb
        + {BLOOM_LOWER_BINDING}.SampleLevel(uv + texel * float2(0.0, -1.0), 0).rgb
        + {BLOOM_LOWER_BINDING}.SampleLevel(uv + texel * float2(0.0, 1.0), 0).rgb) * 2.0;
    sum += {BLOOM_LOWER_BINDING}.SampleLevel(uv + texel * float2(-1.0, -1.0), 0).rgb
        + {BLOOM_LOWER_BINDING}.SampleLevel(uv + texel * float2(1.0, -1.0), 0).rgb
        + {BLOOM_LOWER_BINDING}.SampleLevel(uv + texel * float2(-1.0, 1.0), 0).rgb
        + {BLOOM_LOWER_BINDING}.SampleLevel(uv + texel * float2(1.0, 1.0), 0).rgb;
    float3 here = {BLOOM_HERE_BINDING}.Load(int3(int2(position.xy), 0)).rgb;
    return float4(here + sum / 16.0, 1.0);
}}
"""


def bloom_sizes(extent: "tuple[int, int]") -> "list[tuple[int, int]]":
    """The size of each level of the bloom chain under a picture `extent` pixels."""
    sizes: "list[tuple[int, int]]" = []
    width, height = extent
    for _ in range(BLOOM_LEVELS):
        width, height = max(width // 2, 1), max(height // 2, 1)
        sizes.append((width, height))
    return sizes


class PictureFinish:
    """The anti-aliasing's and bloom's kernels, and the pictures each keeps: the two the
    anti-aliasing draws into in turn, each level of the bloom chain going down and up, and the
    frame before's finished light while the picture is not anti-aliased and a pass reads it, held
    only while each is drawn."""

    def __init__(self, gpu: Any) -> None:
        def kernel(
            label: str, fragment: str, push_format: "str | None", formats: "tuple[str, ...]" = (HDR_COLOR_FORMAT,)
        ) -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=list(formats),
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=fragment,
                push_constant_size=struct.calcsize(push_format) if push_format else 0,
                label=label,
            )

        self.anti_aliasing_kernel = kernel(
            "scene-render-anti-aliasing",
            ANTI_ALIASING_FRAGMENT_SLANG,
            ANTI_ALIASING_PUSH_CONSTANT_FORMAT,
            (HDR_COLOR_FORMAT, VIDEO_LIGHT_FORMAT),
        )
        self.down_kernels = [
            # Only the first level reads the settings, and a kernel whose shaders read no push
            # constants is refused one.
            kernel(
                f"scene-render-bloom-down-{level}",
                bloom_down_slang(level),
                BLOOM_PUSH_CONSTANT_FORMAT if level == 0 else None,
            )
            for level in range(BLOOM_LEVELS)
        ]
        self.up_kernels = [
            kernel(f"scene-render-bloom-up-{level}", bloom_up_slang(level), None)
            for level in range(BLOOM_LEVELS - 1)
        ]
        self.history = PassTargets(HISTORY_TARGETS)
        # Which of the two history pictures the frame before drew, and the view it was drawn
        # through; `None` while there is no frame before to blend with.
        self._drawn_last = 0
        self._viewed_before: Any = None
        self._frame = 0
        # The jitter the anti-aliasing this frame blends for, which the color pass draws with;
        # `None` while this frame is not anti-aliased.
        self._jitter: "tuple[float, float] | None" = None
        # What this frame's anti-aliasing leaves as the frame before once it is drawn: the
        # history picture it draws and the view; nothing changes for a frame never drawn.
        self._planned: "tuple[int, Any] | None" = None
        self.light_kept = PassTargets(LIGHT_KEPT_TARGETS)
        # The view the light kept was drawn through, `None` while it holds no frame before, and
        # this frame's, which it is from the frame this frame's light is copied in.
        self._light_kept_viewed_before: Any = None
        self._light_kept_planned_view: Any = None
        self.bloom_down: "list[Any]" = []
        self.bloom_up: "list[Any]" = []
        self._refused: "set[tuple[str, tuple[int, int]]]" = set()

    def color_view(self, view: Any, extent: "tuple[int, int]") -> Any:
        """The view the color pass draws through: `view` moved by the jitter of this frame's
        `anti_aliasing_passes`, unmoved where it has none."""
        if self._jitter is None:
            return view
        return jittered(view, extent, self._jitter)

    def _held(self, what: str, extent: "tuple[int, int]", fit: Any) -> bool:
        """Whether `fit` acquired what `what` draws into at `extent`; warning once for the size
        where the GPU refuses it, and the picture is drawn without it."""
        try:
            fit()
        except RuntimeError as refusal:
            if (what, extent) not in self._refused:
                self._refused.add((what, extent))
                log.warning(f"Scene Render draws without {what} at {extent[0]}x{extent[1]}: {refusal}")
            return False
        self._refused.discard((what, extent))
        return True

    def anti_aliasing_passes(
        self, gpu: Any, drawn: PassTargets, extent: "tuple[int, int]", view: Any, exposure: float
    ) -> "tuple[list[FramePass], FinishedLight]":
        """The anti-aliasing of the light the color pass draws into `drawn` through
        `color_view(view, …)`, and the light and video it leaves for the passes after; none, and
        the color pass's own, where the GPU refuses its pictures."""
        self._jitter = None
        held_at = self.history.size
        if not self._held("anti-aliasing", extent, lambda: self.history.fit(gpu, *extent)):
            self.turned_off_anti_aliasing()
            return [], FinishedLight.drawn_into(drawn)
        if held_at != extent:
            # Pictures acquired afresh hold nothing of the frames before.
            self._viewed_before = None
        before = self._viewed_before
        self._jitter = jitter_of(self._frame)
        reading, drawing = self._drawn_last, 1 - self._drawn_last
        if before is None:
            constants = anti_aliasing_push_constants(view, view, 0.0, exposure, self._jitter)
        else:
            constants = anti_aliasing_push_constants(view, before, 1.0 - CURRENT_SHARE, exposure, self._jitter)
        self._planned = (drawing, view)
        light, video = self.history[f"history {drawing}"], self.history[f"video history {drawing}"]
        return [
            FramePass(
                "anti-aliasing",
                self.anti_aliasing_kernel,
                {
                    "bindings": {
                        FINISH_LIGHT_BINDING: drawn[HDR_COLOR],
                        FINISH_HISTORY_BINDING: self.history[f"history {reading}"],
                        FINISH_NEARNESS_BINDING: drawn[NEARNESS],
                        FINISH_SHOWN_BINDING: drawn[SHOWN_AS_IT_ARRIVES],
                        FINISH_VIDEO_BINDING: drawn[VIDEO_LIGHT],
                        FINISH_VIDEO_HISTORY_BINDING: self.history[f"video history {reading}"],
                    },
                    "color_targets": [light, video],
                    "extent": extent,
                    "vertex_count": 3,
                    "push_constants": constants,
                },
            )
        ], FinishedLight(light, video, video, video_share_in_alpha=True)

    @property
    def anti_aliases_this_frame(self) -> bool:
        """Whether this frame's `anti_aliasing_passes` blend it into the frames before."""
        return self._jitter is not None

    def light_the_frame_before(self, extent: "tuple[int, int]") -> "tuple[Any, Any] | None":
        """The frame before's finished light at `extent` and the view it was drawn through, for a
        pass of this frame to read: the anti-aliasing's history where this frame is anti-aliased,
        the light `keep_this_frames_light` kept otherwise; `None` where neither holds one."""
        if self.anti_aliases_this_frame:
            if self._viewed_before is None:
                return None
            return self.history[f"history {self._drawn_last}"], self._viewed_before
        if self._light_kept_viewed_before is None or self.light_kept.size != extent:
            return None
        return self.light_kept[LIGHT_KEPT], self._light_kept_viewed_before

    def keep_this_frames_light(
        self, gpu: Any, finished_light: Any, extent: "tuple[int, int]", view: Any
    ) -> "list[tuple[Any, Any]]":
        """The copy keeping `finished_light`, drawn through `view`, for the next frame's
        `light_the_frame_before`: none where this frame is anti-aliased, whose history is kept
        already, or where the GPU refuses the picture, warning once for the size."""
        if self.anti_aliases_this_frame:
            self.let_go_of_the_light_kept()
            return []
        held_at = self.light_kept.size
        kept_for = "reflections, which read the frame before's light,"
        if not self._held(kept_for, extent, lambda: self.light_kept.fit(gpu, *extent)):
            self.let_go_of_the_light_kept()
            return []
        if held_at != extent:
            self._light_kept_viewed_before = None
        self._light_kept_planned_view = view
        return [(finished_light.surface_id, self.light_kept[LIGHT_KEPT])]

    def let_go_of_the_light_kept(self) -> None:
        """Let go of the light kept from the frame before, while no pass reads it."""
        self.light_kept.close()
        self._light_kept_viewed_before = None
        self._light_kept_planned_view = None

    def turned_off_anti_aliasing(self) -> None:
        """Let go of the anti-aliasing's pictures, so it starts afresh when it is next drawn."""
        self.history.close()
        self._viewed_before = None
        self._planned = None
        self._jitter = None

    def drawn(self) -> None:
        """This frame's passes were drawn: what its anti-aliasing drew, or the light it kept, is
        the frame before from now on, and the jitter moves on. A frame planned but never drawn
        changes nothing, so the next reads the last frame before that was drawn."""
        if self._planned is not None:
            self._drawn_last, self._viewed_before = self._planned
            self._planned = None
            self._frame += 1
        if self._light_kept_planned_view is not None:
            self._light_kept_viewed_before = self._light_kept_planned_view
            self._light_kept_planned_view = None

    def bloom_passes(
        self, gpu: Any, light: Any, extent: "tuple[int, int]", exposure: float, threshold: float
    ) -> "tuple[list[FramePass], Any]":
        """The bloom chain under `light`, and the top of the chain the tone map adds; none, and
        `light` itself for the tone map to add nothing from, where the GPU refuses its levels."""
        sizes = bloom_sizes(extent)

        def fit() -> None:
            if [(texture.width, texture.height) for texture in self.bloom_down] == sizes:
                return
            acquired: "list[Any]" = []
            try:
                for size in sizes:
                    acquired.append(gpu.acquire_texture(*size, HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE))
                for size in sizes[:-1]:
                    acquired.append(gpu.acquire_texture(*size, HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE))
            except BaseException:
                for texture in acquired:
                    texture.close()
                raise
            self.turned_off_bloom()
            self.bloom_down, self.bloom_up = acquired[:BLOOM_LEVELS], acquired[BLOOM_LEVELS:]

        if not self._held("bloom", extent, fit):
            return [], light
        settings = struct.pack(BLOOM_PUSH_CONSTANT_FORMAT, within_float32(exposure), within_float32(threshold))
        passes = []
        source = light
        for level, (kernel, target) in enumerate(zip(self.down_kernels, self.bloom_down)):
            passes.append(
                FramePass(
                    "bloom",
                    kernel,
                    {
                        "bindings": {BLOOM_SOURCE_BINDING: source},
                        "color_targets": [target],
                        "extent": sizes[level],
                        "vertex_count": 3,
                        **({"push_constants": settings} if level == 0 else {}),
                    },
                )
            )
            source = target
        lower = self.bloom_down[-1]
        for level in reversed(range(BLOOM_LEVELS - 1)):
            passes.append(
                FramePass(
                    "bloom",
                    self.up_kernels[level],
                    {
                        "bindings": {BLOOM_LOWER_BINDING: lower, BLOOM_HERE_BINDING: self.bloom_down[level]},
                        "color_targets": [self.bloom_up[level]],
                        "extent": sizes[level],
                        "vertex_count": 3,
                    },
                )
            )
            lower = self.bloom_up[level]
        return passes, lower

    def turned_off_bloom(self) -> None:
        """Let go of the bloom chain's levels."""
        for texture in self.bloom_down + self.bloom_up:
            texture.close()
        self.bloom_down, self.bloom_up = [], []
