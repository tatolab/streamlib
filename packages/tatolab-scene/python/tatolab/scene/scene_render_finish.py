# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's finish of the stage camera's picture: temporal anti-aliasing and bloom, drawn
between the color pass and the tone map.

Anti-aliasing moves the color pass's picture by a different fraction of a pixel each frame,
along the Halton (2, 3) sequence, and blends each frame into the picture kept from the frames
before, found where the same point was a frame earlier by how it moved since, as
`scene_render_motion` measures it. What the frames before hold is first clipped to the spread of the colors around
the pixel this frame, so a surface that moved leaves no trail, and blended by brightness so a
bright pixel does not flicker. This is the method Karis lays out ("High Quality Temporal
Supersampling", 2014), with the variance clipping of Salvi ("An Excursion in Temporal
Supersampling", 2016) and the five-tap Catmull-Rom read of the history Jimenez's SMAA T2x uses.
A camera card's or background's video takes nothing from the frames before, since it is live and
its card's motion says nothing of how what it shows moves. The set's light and the video are anti-aliased
apart, each clipped against its own frames before and blended with the same weights, so the video
taken out of the finished light leaves the set's light alone. What the frame hands on is then
sharpened, as `scene_render_sharpening` lays out, and the history the next frame reads is not.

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

from tatolab.sdk import log

from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_frame_passes import (
    COPY_OUT,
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
    ProgramTargets,
)
from .scene_render_frame_program import Choice, ExtentOf, FrameCopy, PerFrame, ProgramTexture
from .scene_render_motion import NOWHERE_IN_THE_FRAME_BEFORE
from .scene_render_sharpening import Sharpening

#: The bindings the anti-aliasing reads this frame's light, the frames before, this frame's
#: depth, its share shown as it arrives, its video's light, the frames before's video and how each
#: pixel moved since the frame before through.
FINISH_LIGHT_BINDING = "finish_light"
FINISH_HISTORY_BINDING = "finish_history"
FINISH_NEARNESS_BINDING = "finish_nearness"
FINISH_SHOWN_BINDING = "finish_shown"
FINISH_VIDEO_BINDING = "finish_video"
FINISH_VIDEO_HISTORY_BINDING = "finish_video_history"
FINISH_MOTION_BINDING = "finish_motion"
#: The bindings the bloom chain reads through: a level going down, and going up the level below
#: and the one it adds to.
BLOOM_SOURCE_BINDING = "bloom_source"
BLOOM_LOWER_BINDING = "bloom_lower"
BLOOM_HERE_BINDING = "bloom_here"

#: How many times bloom halves the picture.
BLOOM_LEVELS = 4
#: How many frames the jitter runs through before it repeats, which the three bits from
#: `JITTER_PHASE_SHIFT` of the scene's flags count.
JITTER_PHASES = 8
#: The share of this frame's light in each anti-aliased pixel, where the frames before are kept.
CURRENT_SHARE = 0.1
#: How many times wider than the spread of the colors around a pixel the frames before may
#: stray from them where the point drawn there has not moved.
STILL_WIDENING = 2.0
#: The motion, in pixels, below which a point stands still: a still one's motion is worked out to a
#: few thousandths of a pixel, and even that much mixes a bright neighbor into a dark edge.
STANDS_STILL_WITHIN = 1.0 / 64.0

#: The temporal histories the anti-aliasing draws its light and its video into, each frame's
#: read by the next, the video's share in its alpha.
HISTORY = "anti-aliasing light"
VIDEO_HISTORY = "anti-aliasing video"
#: The name the finished light of a frame that is not anti-aliased is kept under, copied in after
#: its passes, for a pass of the next frame to read as the anti-aliasing's history is read.
LIGHT_KEPT = "light kept"
LIGHT_KEPT_TARGETS = {LIGHT_KEPT: (HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE)}

#: `float kept_share; float exposure; float2 jitter;`: the share kept from the frames before, 0 to
#: take none, and how far this frame's picture is moved, in pixels.
ANTI_ALIASING_PUSH_CONSTANT_FORMAT = "<4f"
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
    kept_share: float, exposure: float, jitter: "tuple[float, float]"
) -> bytes:
    """The block the anti-aliasing reads for a picture moved by `jitter`, keeping `kept_share` of
    the frames before."""
    return struct.pack(ANTI_ALIASING_PUSH_CONSTANT_FORMAT, kept_share, within_float32(exposure), *jitter)


#: The anti-aliasing's blend of this frame into the frames before.
ANTI_ALIASING_FRAGMENT_SLANG = f"""
struct AntiAliasing {{
    float kept_share;
    float exposure;
    float2 jitter;
}};
[[vk::push_constant]] ConstantBuffer<AntiAliasing> settings;

static const float STILL_WIDENING = {STILL_WIDENING};
static const float STANDS_STILL_WITHIN = {STANDS_STILL_WITHIN};

[[vk::binding(0, 0)]] Sampler2D {FINISH_LIGHT_BINDING};
[[vk::binding(1, 0)]] Sampler2D {FINISH_HISTORY_BINDING};
[[vk::binding(2, 0)]] Sampler2D {FINISH_NEARNESS_BINDING};
[[vk::binding(3, 0)]] Sampler2D {FINISH_SHOWN_BINDING};
[[vk::binding(4, 0)]] Sampler2D {FINISH_VIDEO_BINDING};
[[vk::binding(5, 0)]] Sampler2D {FINISH_VIDEO_HISTORY_BINDING};
[[vk::binding(6, 0)]] Sampler2D {FINISH_MOTION_BINDING};

float3 to_ycocg(float3 c) {{
    return float3(0.25 * c.r + 0.5 * c.g + 0.25 * c.b, 0.5 * c.r - 0.5 * c.b,
                  -0.25 * c.r + 0.5 * c.g - 0.25 * c.b);
}}

float3 from_ycocg(float3 c) {{
    float t = c.x - c.z;
    return float3(t + c.y, c.x + c.z, t - c.y);
}}

float brightness(float3 c) {{
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}}

// One read of the frames before, as it is, or as bright as it is seen, from 0 to 1, where `as_seen`.
float4 history_read(Sampler2D history, float2 uv, bool as_seen) {{
    float4 light = history.SampleLevel(uv, 0);
    if (as_seen) light.rgb /= 1.0 + brightness(light.rgb) * settings.exposure;
    return light;
}}

// The frames before at `uv`, read through a Catmull-Rom filter in five bilinear reads, so the
// history stays sharp as it is read again each frame. Read `as_seen`, a surface many times
// brighter than white weighs no more than it shows, so none of it runs over its edge.
float4 history_at(Sampler2D history, float2 uv, float2 size, bool as_seen) {{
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
    float4 sum = history_read(history, float2(at12.x, at0.y), as_seen) * (w12.x * w0.y)
        + history_read(history, float2(at0.x, at12.y), as_seen) * (w0.x * w12.y)
        + history_read(history, at12, as_seen) * (w12.x * w12.y)
        + history_read(history, float2(at3.x, at12.y), as_seen) * (w3.x * w12.y)
        + history_read(history, float2(at12.x, at3.y), as_seen) * (w12.x * w3.y);
    float weight = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    float4 light = max(sum / weight, 0.0);
    if (as_seen) light.rgb /= max(1.0 - brightness(light.rgb) * settings.exposure, 1e-4);
    return light;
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
    float count;
    float4 sum;
    float4 squares;
    float4 lowest;
    float4 highest;
}};

Spread no_spread() {{
    Spread spread;
    spread.count = 0.0;
    spread.sum = 0.0;
    spread.squares = 0.0;
    spread.lowest = float4(1e30, 1e30, 1e30, 1e30);
    spread.highest = float4(-1e30, -1e30, -1e30, -1e30);
    return spread;
}}

void spread_over(inout Spread spread, float4 there) {{
    float4 seen = float4(to_ycocg(there.rgb), there.a);
    spread.count += 1.0;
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
    float4 mean = spread.sum / spread.count;
    float4 deviation = sqrt(max(spread.squares / spread.count - mean * mean, 0.0));
    float4 seen_kept = float4(to_ycocg(kept.rgb), kept.a);
    float4 apart = seen_kept - mean;
    // What a GPU's division and a 16-bit float round away of the light kept is not a color that
    // strayed: the share the set covers is 1 all around most pixels, and kept a rounding short of
    // it, would pull the whole color to the mean.
    float4 rounding = float4(spread.highest.xxx, spread.highest.w) / 512.0;
    float4 units = abs(apart / max(deviation * widening, max(rounding, 1e-5)));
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
    float kept_share = settings.kept_share;
    if (kept_share <= 0.0) return finished(here);
    float exposure = settings.exposure;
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
            float2 apart_here = float2(float(x), float(y)) - settings.jitter;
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
    // Where what is drawn here was the frame before, by how it moved since: the nearest of what is
    // drawn around the pixel, so the smoothed edge of what moves goes with it.
    int2 nearest_at = pixel;
    float nearest = {FINISH_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    for (int beside = 0; beside < 9; beside++) {{
        int2 at = clamp(pixel + int2(beside % 3 - 1, beside / 3 - 1), int2(0, 0), int2(width, height) - 1);
        float nearness = {FINISH_NEARNESS_BINDING}.Load(int3(at, 0)).r;
        if (nearness > nearest) {{
            nearest = nearness;
            nearest_at = at;
        }}
    }}
    float2 motion = {FINISH_MOTION_BINDING}.Load(int3(nearest_at, 0)).xy;
    if (all(motion == {NOWHERE_IN_THE_FRAME_BEFORE})) return finished(current);
    if (length(motion) < STANDS_STILL_WITHIN) motion = 0.0;
    float2 uv = (float2(pixel) + 0.5 - motion) / size;
    if (any(uv < 0.0) || any(uv > 1.0)) return finished(current);
    // Video the frames before left where no card is drawn around the pixel now is clipped to
    // none, so it is not read. Beside a card both are read as they are, so the video still comes
    // out of the light it is in.
    float4 kept_video = any_video_around ? history_at({FINISH_VIDEO_HISTORY_BINDING}, uv, size, false) : 0.0;
    SetAndVideo kept = taken_apart(history_at({FINISH_HISTORY_BINDING}, uv, size, !any_video_around), kept_video);
    // The box is widened where the point barely moved, so a gap thinner than a pixel, which the
    // jitter hits in some frames and misses in others, settles instead of flickering; it is at
    // its tightest from two pixels of motion.
    float moved = length(motion);
    // Just past a bright edge, some of the jitter's frames draw the light beside the pixel and some
    // draw none around it, which would throw away what the others gathered. Where the point stands
    // still the box takes in the ring one pixel farther out, whose light no frame misses.
    if (moved == 0.0) {{
        for (int out_there = 0; out_there < 9; out_there++) {{
            if (out_there == 4) continue;
            int2 at = pixel + 2 * int2(out_there % 3 - 1, out_there / 3 - 1);
            at = clamp(at, int2(0, 0), int2(width, height) - 1);
            float video_share = saturate({FINISH_SHOWN_BINDING}.Load(int3(at, 0)).r);
            // A card's video none of which is drawn around the pixel is not the set's light.
            if (video_share > 0.0 && !any_video_around) continue;
            SetAndVideo there = drawn_at(at, video_share, any_video_around);
            spread_over(set_spread, there.set);
            if (any_video_around) spread_over(video_spread, there.video);
        }}
    }}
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


class PictureFinish:
    """The anti-aliasing's and bloom's kernels, and the pictures the frame program holds for
    each: the temporal histories the anti-aliasing draws into, each level of the bloom chain going
    down and up, and the frame before's finished light while the picture is not anti-aliased and a
    pass reads it."""

    #: The parts of the frame its pictures belong to, which a refusal of them names.
    ANTI_ALIASING = "anti-aliasing"
    BLOOM = "bloom"
    LIGHT_KEPT_PART = "reflections and bounced light, which read the frame before's light,"
    #: The enable flag that runs the bloom chain.
    BLOOM_FLAG = "bloom"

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
        self.sharpening = Sharpening(gpu)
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
        usage = tuple(DRAWN_AND_READ_USAGE)
        self.history = ProgramTexture(HISTORY, HDR_COLOR_FORMAT, usage, history=True)
        self.video_history = ProgramTexture(VIDEO_HISTORY, VIDEO_LIGHT_FORMAT, usage, history=True)
        # Held by the node, not the program: one texture, read before this frame's light is
        # copied into it.
        self.light_kept = PassTargets(LIGHT_KEPT_TARGETS)
        self.bloom_down = [
            ProgramTexture(f"bloom down {level}", HDR_COLOR_FORMAT, usage, shift=level + 1) for level in range(BLOOM_LEVELS)
        ]
        self.bloom_up = [
            ProgramTexture(f"bloom up {level}", HDR_COLOR_FORMAT, usage, shift=level + 1)
            for level in range(BLOOM_LEVELS - 1)
        ]
        # The view the frame before was drawn through, `None` while there is no frame before to
        # blend with, and the extent the history it drew is held at.
        self._viewed_before: Any = None
        self._history_extent: "tuple[int, int] | None" = None
        self._frame = 0
        # The jitter the anti-aliasing this frame blends for, which the color pass draws with;
        # `None` while this frame is not anti-aliased.
        self._jitter: "tuple[float, float] | None" = None
        # The view this frame's anti-aliasing leaves as the frame before once it is drawn;
        # nothing changes for a frame never drawn.
        self._planned: Any = None
        # Whether this frame's anti-aliasing goes on from the frame before: one of another shot does
        # not, and once it is drawn the next goes on from it.
        self._goes_on = False
        # The view the light kept was drawn through, `None` while it holds no frame before, and
        # this frame's view, which it is from the frame this frame's light is copied in.
        self._light_kept_viewed_before: Any = None
        self._light_kept_planned_view: Any = None
        self._refused: "set[tuple[str, tuple[int, int]]]" = set()

    def color_view(self, view: Any, extent: "tuple[int, int]") -> Any:
        """The view the color pass draws through: `view` moved by the jitter of this frame's
        `anti_aliasing_passes`, unmoved where it has none."""
        if self._jitter is None:
            return view
        return jittered(view, extent, self._jitter)

    def refused(self, part: str, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold what `part` draws into at `extent`, for `reason`: warned
        about once for the size, and the picture is drawn without it."""
        if (part, extent) not in self._refused:
            self._refused.add((part, extent))
            log.warning(f"Scene Render draws without {part} at {extent[0]}x{extent[1]}: {reason}")
        if part == self.ANTI_ALIASING:
            self.turned_off_anti_aliasing()

    def anti_aliasing_passes(
        self,
        drawn: ProgramTargets,
        extent: "tuple[int, int]",
        view: Any,
        exposure: float,
        motion: Any,
        goes_on: bool,
    ) -> "tuple[list[FramePass], FinishedLight]":
        """The anti-aliasing of the light the color pass draws into `drawn` through
        `color_view(view, …)`, sharpened, and the light and video it leaves for the passes after. The frames
        before are found by `motion`, how each pixel moved since the last one, and forgotten where
        this frame does not go on from it, as `goes_on` says."""
        if self._history_extent != extent:
            # Pictures held afresh hold nothing of the frames before.
            self._viewed_before = None
            self._history_extent = extent
        self._goes_on = goes_on
        self._jitter = jitter_of(self._frame)
        kept_share = 1.0 - CURRENT_SHARE if goes_on and self._viewed_before is not None else 0.0
        constants = anti_aliasing_push_constants(kept_share, exposure, self._jitter)
        self._planned = view
        light, video = self.history.current, self.video_history.current
        return [
            FramePass(
                "anti-aliasing",
                self.anti_aliasing_kernel,
                {
                    "bindings": {
                        FINISH_LIGHT_BINDING: drawn[HDR_COLOR],
                        FINISH_HISTORY_BINDING: self.history.previous,
                        FINISH_NEARNESS_BINDING: drawn[NEARNESS],
                        FINISH_SHOWN_BINDING: drawn[SHOWN_AS_IT_ARRIVES],
                        FINISH_VIDEO_BINDING: drawn[VIDEO_LIGHT],
                        FINISH_VIDEO_HISTORY_BINDING: self.video_history.previous,
                        FINISH_MOTION_BINDING: motion,
                    },
                    "color_targets": [light, video],
                    "extent": ExtentOf(),
                    "vertex_count": 3,
                    "push_constants": PerFrame(constants),
                },
            ),
            self.sharpening.of(light, video, exposure),
        ], FinishedLight(self.sharpening.light, video, video, video_share_in_alpha=True)

    @property
    def anti_aliasing_textures(self) -> "tuple[ProgramTexture, ...]":
        """Every texture the anti-aliasing draws into."""
        return self.history, self.video_history, self.sharpening.light

    @property
    def anti_aliases_this_frame(self) -> bool:
        """Whether this frame's `anti_aliasing_passes` blend it into the frames before."""
        return self._jitter is not None

    @property
    def jitter_phase(self) -> int:
        """Which frame of the jitter's `JITTER_PHASES` this one is, 0 where it is not anti-aliased."""
        return self._frame % JITTER_PHASES if self.anti_aliases_this_frame else 0

    def light_the_frame_before(self, extent: "tuple[int, int]") -> "tuple[Any, Any]":
        """The frame before's finished light at `extent`, for a pass of this frame to read, and
        the view it was drawn through, `None` where it holds no frame before: the anti-aliasing's
        history where this frame is anti-aliased, the light `keep_this_frames_light` keeps
        otherwise; the light kept is `None` where it holds none."""
        if self.anti_aliases_this_frame:
            return self.history.previous, self._viewed_before if self._goes_on else None
        if self.light_kept.size != extent:
            return None, None
        return self.light_kept[LIGHT_KEPT], self._light_kept_viewed_before

    def keep_this_frames_light(
        self, gpu: Any, finished_light: Any, extent: "tuple[int, int]", view: Any
    ) -> "list[FrameCopy]":
        """The copy keeping `finished_light`, drawn through `view`, for the next frame's
        `light_the_frame_before`: none where this frame is anti-aliased, whose history is kept
        already, or where the GPU refuses the picture, warning once for the size."""
        if self.anti_aliases_this_frame:
            self.let_go_of_the_light_kept()
            return []
        held_at = self.light_kept.size
        try:
            self.light_kept.fit(gpu, *extent)
        except RuntimeError as refusal:
            self.refused(self.LIGHT_KEPT_PART, extent, str(refusal))
            self.let_go_of_the_light_kept()
            return []
        self._refused.discard((self.LIGHT_KEPT_PART, extent))
        if held_at != extent:
            self._light_kept_viewed_before = None
        self._light_kept_planned_view = view
        return [FrameCopy(finished_light, self.light_kept[LIGHT_KEPT], COPY_OUT)]

    def let_go_of_the_light_kept(self) -> None:
        """Let go of the light kept from the frame before, while no pass reads it."""
        self.light_kept.close()
        self._light_kept_viewed_before = None
        self._light_kept_planned_view = None

    def turned_off_anti_aliasing(self) -> None:
        """Forget the anti-aliasing's frames before, so it starts afresh when it is next drawn."""
        self._viewed_before = None
        self._history_extent = None
        self._planned = None
        self._jitter = None

    def not_anti_aliased_this_frame(self) -> None:
        """This frame is not anti-aliased: the color pass draws unmoved."""
        self.turned_off_anti_aliasing()

    def drawn(self, parts: "set[str]", extent: "tuple[int, int]") -> None:
        """This frame's passes were drawn with `parts` at `extent`: what its anti-aliasing drew,
        or the light it kept, is the frame before from now on, the jitter moves on, and a later
        refusal of each part is warned about again. A frame planned but never drawn changes
        nothing, so the next reads the last frame before that was drawn."""
        self._refused -= {(part, extent) for part in parts}
        if self._planned is not None:
            self._viewed_before = self._planned
            self._planned = None
            self._frame += 1
        if self._light_kept_planned_view is not None:
            self._light_kept_viewed_before = self._light_kept_planned_view
            self._light_kept_planned_view = None

    def bloom_passes(
        self, light: Any, exposure: float, threshold: float, glowing: bool
    ) -> "tuple[list[FramePass], Any]":
        """The bloom chain under `light`, run while the flag `BLOOM_FLAG` is on, and what the
        tone map adds: the top of the chain where it is `glowing` this frame, `light` itself
        otherwise, which it adds nothing from. The chain's levels are held by the program from the
        first frame bloom is turned on, and stay held while it is off: the flag skips the chain
        and the selector reads `light`, so turning bloom back on declares nothing again."""
        settings = PerFrame(struct.pack(BLOOM_PUSH_CONSTANT_FORMAT, within_float32(exposure), within_float32(threshold)))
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
                        "extent": ExtentOf(level + 1),
                        "vertex_count": 3,
                        **({"push_constants": settings} if level == 0 else {}),
                    },
                    self.BLOOM_FLAG,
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
                        "extent": ExtentOf(level + 1),
                        "vertex_count": 3,
                    },
                    self.BLOOM_FLAG,
                )
            )
            lower = self.bloom_up[level]
        return passes, Choice((lower, light), 0 if glowing else 1)
