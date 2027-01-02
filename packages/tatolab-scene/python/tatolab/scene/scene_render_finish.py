# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's finish of the stage camera's picture: temporal anti-aliasing, drawn between
the color pass and the tone map.

Anti-aliasing moves the color pass's picture by a different fraction of a pixel each frame,
along the Halton (2, 3) sequence, and blends each frame into the picture kept from the frames
before, found where the same point was a frame earlier by how it moved since, as
`scene_render_motion` measures it. What the frames before hold is first clipped to the spread of the colors around
the pixel this frame, and blended by brightness so a bright pixel does not flicker. Where something
nearer stood in front of a point the frame before and has moved off it, they hold that thing's light and
none of the point's, so none of it is kept: over a wall of many colors the clipping alone lets a trail of it through. This is the method Karis lays out ("High Quality Temporal
Supersampling", 2014), with the variance clipping of Salvi ("An Excursion in Temporal
Supersampling", 2016) and the five-tap Catmull-Rom read of the history Jimenez's SMAA T2x uses.
A camera card's or background's video takes nothing from the frames before, since it is live and
its card's motion says nothing of how what it shows moves; nor does the inside of a surface in a
frame a live picture its material reads changed in. The set's light and the video are anti-aliased
apart, each clipped against its own frames before and blended with the same weights, so the video
taken out of the finished light leaves the set's light alone. What the frame hands on is then
sharpened, as `scene_render_sharpening` lays out, and the history the next frame reads is not.

The scene may be drawn smaller than the picture. The anti-aliasing then rebuilds the picture's size:
the frames before are kept at that size, each frame's jitter draws other points of it, over more
frames before it repeats, and a pixel takes of this frame by how near to its center the nearest point drawn lies.
"""

from __future__ import annotations

import math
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
    SURFACE_MOTION,
    VIDEO_LIGHT,
    VIDEO_LIGHT_FORMAT,
    FinishedLight,
    FramePass,
    PassTargets,
    ProgramTargets,
)
from .scene_render_frame_program import ExtentOf, FrameCopy, PerFrame, ProgramTexture
from .scene_render_motion import MOTION_FORMAT, NOWHERE_IN_THE_FRAME_BEFORE
from .scene_render_sharpening import Sharpening
from .scene_render_targets import DEPTH_DRAWN_USAGE, DEPTH_TEXTURE_FORMAT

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
FINISH_SURFACE_MOTION_BINDING = "finish_surface_motion"
FINISH_NEARNESS_BEFORE_BINDING = "finish_nearness_before"

DRAWN_SIZE_DESCRIPTION = (
    "How large the scene is drawn, as a share of the picture's size each way, which the "
    "anti-aliasing rebuilds from the frames before: 0.67 draws under half the pixels and 0.5 a "
    "quarter, faster at 4K and a little softer. Read while the anti-aliasing is on."
)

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

#: How much nearer the camera than a point, as a share of its distance, what was drawn there the frame
#: before stood in front of it, and how near what is drawn now is to be the same thing.
IN_FRONT_BY = 0.05
#: The least, in one over the distance, that is in front: what a 16-bit float drops of the smallest.
LEAST_IN_FRONT = 1e-7
#: How far what stood in front moves off a point in a frame to have uncovered it, as a share of how far
#: the point itself moves, and the most that is, in pixels. Where the camera moves, a floor's rows and
#: edges a little apart in depth each move a little differently, and lose no frames kept to it.
UNCOVERS_FROM_A_SHARE_OF_THE_MOTION = 0.25
UNCOVERS_FROM_AT_MOST = 0.25

#: The temporal histories the anti-aliasing draws its light and its video into, each frame's
#: read by the next, the video's share in its alpha.
HISTORY = "anti-aliasing light"
VIDEO_HISTORY = "anti-aliasing video"
#: One over the distance of the nearest thing drawn at or beside each pixel, by which the next frame tells
#: what it uncovers. It is not the nearness, which each frame measures between its own near and far depths.
NEARNESS_HISTORY = "anti-aliasing nearness"
#: The name the finished light of a frame that is not anti-aliased is kept under, copied in after
#: its passes, for a pass of the next frame to read as the anti-aliasing's history is read.
LIGHT_KEPT = "light kept"
LIGHT_KEPT_TARGETS = {LIGHT_KEPT: (HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE)}

#: `float kept_share; float exposure; float2 jitter; float near; float far;`: the share kept from the
#: frames before, 0 to take none, how far this frame's picture is moved, in pixels, and the near and
#: far depths its nearness is measured between.
ANTI_ALIASING_PUSH_CONSTANT_FORMAT = "<6f"


def within_float32(number: float) -> float:
    """`number`, at least 0 and at most the largest 32-bit float, as a push constant holds it."""
    return min(max(number, 0.0), FLOAT32_LARGEST)


def jitter_phases_of(drawn_share: float) -> int:
    """How many frames the jitter runs through for a scene drawn at `drawn_share` of the picture's
    size each way: enough that each pixel of the picture has as many points drawn in it."""
    return math.ceil(JITTER_PHASES / drawn_share**2 - 1e-6)


def halton(index: int, base: int) -> float:
    """The `index`th number, from 1, of the Halton sequence in `base`, between 0 and 1."""
    result, fraction = 0.0, 1.0
    while index > 0:
        fraction /= base
        result += fraction * (index % base)
        index //= base
    return result


def jitter_of(frame: int, phases: int = JITTER_PHASES) -> "tuple[float, float]":
    """How far frame number `frame` moves the picture, in pixels across and down, each between
    -0.5 and 0.5, the same again after `phases` frames."""
    phase = frame % phases + 1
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
    kept_share: float, exposure: float, jitter: "tuple[float, float]", near: float, far: float
) -> bytes:
    """The block the anti-aliasing reads for a picture moved by `jitter` and seen between the depths
    `near` and `far`, keeping `kept_share` of the frames before."""
    return struct.pack(
        ANTI_ALIASING_PUSH_CONSTANT_FORMAT, kept_share, within_float32(exposure), *jitter, near, far
    )


#: The anti-aliasing's blend of this frame into the frames before.
_ANTI_ALIASING_SLANG = f"""
// Whether the scene was drawn smaller than the picture this rebuilds from it.
static const bool REBUILDS = IT_REBUILDS;

struct AntiAliasing {{
    float kept_share;
    float exposure;
    float2 jitter;
    float near;
    float far;
}};
[[vk::push_constant]] ConstantBuffer<AntiAliasing> settings;

static const float STILL_WIDENING = {STILL_WIDENING};
static const float STANDS_STILL_WITHIN = {STANDS_STILL_WITHIN};
static const float IN_FRONT_BY = {IN_FRONT_BY};
static const float LEAST_IN_FRONT = {LEAST_IN_FRONT};
static const float UNCOVERS_FROM_A_SHARE_OF_THE_MOTION = {UNCOVERS_FROM_A_SHARE_OF_THE_MOTION};
static const float UNCOVERS_FROM_AT_MOST = {UNCOVERS_FROM_AT_MOST};

[[vk::binding(0, 0)]] Sampler2D {FINISH_LIGHT_BINDING};
[[vk::binding(1, 0)]] Sampler2D {FINISH_HISTORY_BINDING};
[[vk::binding(2, 0)]] Sampler2D {FINISH_NEARNESS_BINDING};
[[vk::binding(3, 0)]] Sampler2D {FINISH_SHOWN_BINDING};
[[vk::binding(4, 0)]] Sampler2D {FINISH_VIDEO_BINDING};
[[vk::binding(5, 0)]] Sampler2D {FINISH_VIDEO_HISTORY_BINDING};
[[vk::binding(6, 0)]] Sampler2D {FINISH_MOTION_BINDING};
[[vk::binding(7, 0)]] Sampler2D {FINISH_SURFACE_MOTION_BINDING};
[[vk::binding(8, 0)]] Sampler2D {FINISH_NEARNESS_BEFORE_BINDING};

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

// Whether all that is drawn around `pixel` is a surface whose material reads a live picture that
// changed this frame. How the surface moved says nothing of how what it shows did, so the frames
// before would trail behind what moves there. Its edge goes with the surface and keeps them.
bool within_a_live_picture_shown_anew(int2 pixel, int2 size) {{
    float shown_here = {FINISH_SURFACE_MOTION_BINDING}.Load(int3(pixel, 0)).z;
    for (int beside = 0; beside < 9; beside++) {{
        // The pixel itself first, which settles it for most.
        int around = (beside + 4) % 9;
        int2 at = clamp(pixel + int2(around % 3 - 1, around / 3 - 1), int2(0, 0), size - 1);
        if (shown_here < 0.5 || {FINISH_SURFACE_MOTION_BINDING}.Load(int3(at, 0)).z != shown_here) return false;
        if ({FINISH_NEARNESS_BINDING}.Load(int3(at, 0)).r <= 0.0) return false;
    }}
    return true;
}}

// How well the frames before foretold the points drawn at and beside `pixel` this frame, 1 where
// they hold what was drawn there. Detail finer than the points drawn is missed by some frames whole,
// whose narrow spread of colors would clip it away, though the frames before have it right.
float how_well_the_history_foretold(int2 pixel, int2 size) {{
    float farthest_off = 0.0;
    for (int beside = 1; beside < 9; beside += beside == 3 || beside == 4 ? 1 : 2) {{
        int2 at = clamp(pixel + int2(beside % 3 - 1, beside / 3 - 1), int2(0, 0), size - 1);
        float3 drawn = {FINISH_LIGHT_BINDING}.Load(int3(at, 0)).rgb;
        float2 uv = (float2(at) + 0.5 - settings.jitter) / float2(size);
        float3 foretold = {FINISH_HISTORY_BINDING}.SampleLevel(uv, 0).rgb;
        float3 off = abs(drawn - foretold);
        float3 both = drawn + foretold;
        float most_off = max(off.r, max(off.g, off.b)) / (max(both.r, max(both.g, both.b)) + 0.01 / settings.exposure);
        farthest_off = max(farthest_off, most_off);
    }}
    return 1.0 - smoothstep(0.1, 0.25, farthest_off);
}}

// Whether what the frame before drew at or beside `uv` stood in front of what is drawn at `nearest_at`, which
// moved by `motion` since, and has moved off it. An edge that moves along with what is drawn here is
// still around the pixel, however the picture's pixels fall on the two. All is told by one over the distance.
bool uncovered_this_frame(int2 pixel, int2 nearest_at, bool any_drawn, float2 motion, float2 uv, int2 size) {{
    uint width, height;
    {FINISH_NEARNESS_BEFORE_BINDING}.GetDimensions(width, height);
    int2 before = clamp(int2(uv * float2(float(width), float(height))), int2(0, 0), int2(width, height) - 1);
    float stood_there = {FINISH_NEARNESS_BEFORE_BINDING}.Load(int3(before, 0)).r;
    float it_stood = any_drawn ? {FINISH_SURFACE_MOTION_BINDING}.Load(int3(nearest_at, 0)).w : 0.0;
    float in_front_from = it_stood * (1.0 + IN_FRONT_BY) + LEAST_IN_FRONT;
    bool only_beside = stood_there <= in_front_from;
    if (only_beside) {{
        // The light of the pixels around is mixed into this one's, so what has just left the last of them
        // counts too, but where the camera moves: a railing's gaps would be drawn afresh each frame, and shimmer.
        if (length(motion) >= STANDS_STILL_WITHIN) return false;
        for (int corner = 0; corner < 4; corner++) {{
            int2 beside = clamp(before + int2(corner % 2, corner / 2) * 2 - 1, int2(0, 0), int2(width, height) - 1);
            stood_there = max(stood_there, {FINISH_NEARNESS_BEFORE_BINDING}.Load(int3(beside, 0)).r);
        }}
        if (stood_there <= in_front_from) return false;
    }}
    float uncovers_from =
        clamp(length(motion) * UNCOVERS_FROM_A_SHARE_OF_THE_MOTION, STANDS_STILL_WITHIN, UNCOVERS_FROM_AT_MOST);
    for (int around = 0; around < 25; around++) {{
        int2 at = clamp(pixel + int2(around % 5 - 2, around / 5 - 2), int2(0, 0), size - 1);
        if ({FINISH_NEARNESS_BINDING}.Load(int3(at, 0)).r <= 0.0) continue;
        if ({FINISH_SURFACE_MOTION_BINDING}.Load(int3(at, 0)).w < stood_there * (1.0 - IN_FRONT_BY)) continue;
        if (only_beside || distance({FINISH_MOTION_BINDING}.Load(int3(at, 0)).xy, motion) < uncovers_from) return false;
    }}
    return true;
}}

struct Finished {{
    float4 light : SV_Target0;
    float4 video : SV_Target1;
    float one_over_distance : SV_Target2;
}};

Finished finished(SetAndVideo apart, float nearest) {{
    Finished result;
    result.light = apart.set + apart.video;
    result.video = apart.video;
    result.one_over_distance = nearest > 0.0
        ? nearest * (1.0 / settings.near - 1.0 / settings.far) + 1.0 / settings.far : 0.0;
    return result;
}}

// The set's light and a card's video are each anti-aliased against their own frames before, with
// the same weights, so the video taken out of the finished light leaves the set's light alone.
Finished main(float4 position : SV_Position) {{
    // The pixel drawn that the picture's lies in, and where in it the picture's center does.
    int2 pixel = int2(position.xy);
    float2 center = 0.0;
    uint width, height;
    {FINISH_LIGHT_BINDING}.GetDimensions(width, height);
    float2 size = float2(float(width), float(height));
    float2 picture_size = size;
    float2 pixels_drawn = 1.0;
    if (REBUILDS) {{
        uint picture_width, picture_height;
        {FINISH_HISTORY_BINDING}.GetDimensions(picture_width, picture_height);
        picture_size = float2(float(picture_width), float(picture_height));
        pixels_drawn = size / picture_size;
        float2 drawn_at_place = position.xy * pixels_drawn;
        pixel = min(int2(drawn_at_place), int2(width, height) - 1);
        center = drawn_at_place - (float2(pixel) + 0.5);
    }}
    // What is drawn here is found in the frame before by how the nearest of what is drawn around the
    // pixel moved since, so the smoothed edge of what moves goes with it.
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
    if (!REBUILDS && kept_share <= 0.0) return finished(here, nearest);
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
    // Rebuilding, what falls within the picture's own small pixel is taken apart from the rest, by
    // how near its center it lies.
    SetAndVideo within;
    within.set = 0.0;
    within.video = 0.0;
    float within_weight = 0.0;
    float nearest_drawn = 0.0;
    for (int y = -1; y <= 1; y++) {{
        for (int x = -1; x <= 1; x++) {{
            int2 at = clamp(pixel + int2(x, y), int2(0, 0), int2(width, height) - 1);
            SetAndVideo there = drawn_at(at, video_share_around[(y + 1) * 3 + x + 1], any_video_around);
            spread_over(set_spread, there.set);
            if (any_video_around) spread_over(video_spread, there.video);
            float2 apart_here = float2(float(x), float(y)) - settings.jitter - center;
            float weight = exp(-2.29 * dot(apart_here, apart_here))
                / (1.0 + brightness(there.set.rgb + there.video.rgb) * exposure);
            filtered.set += there.set * weight;
            filtered.video += there.video * weight;
            filtered_weight += weight;
            if (REBUILDS) {{
                float2 of_the_picture = apart_here / pixels_drawn;
                float near = exp(-2.29 * dot(of_the_picture, of_the_picture));
                float small_weight = near / (1.0 + brightness(there.set.rgb + there.video.rgb) * exposure);
                within.set += there.set * small_weight;
                within.video += there.video * small_weight;
                within_weight += small_weight;
                nearest_drawn = max(nearest_drawn, near);
            }}
        }}
    }}
    SetAndVideo current;
    current.set = filtered.set / max(filtered_weight, 1e-6);
    current.video = filtered.video / max(filtered_weight, 1e-6);
    if (REBUILDS && kept_share <= 0.0) return finished(current, nearest);
    if (within_a_live_picture_shown_anew(pixel, int2(width, height))) return finished(current, nearest);
    float2 motion = {FINISH_MOTION_BINDING}.Load(int3(nearest_at, 0)).xy;
    if (all(motion == {NOWHERE_IN_THE_FRAME_BEFORE})) return finished(current, nearest);
    if (length(motion) < STANDS_STILL_WITHIN) motion = 0.0;
    float2 uv = REBUILDS ? position.xy / picture_size - motion / size : (float2(pixel) + 0.5 - motion) / size;
    if (any(uv < 0.0) || any(uv > 1.0)) return finished(current, nearest);
    if (uncovered_this_frame(pixel, nearest_at, nearest > 0.0, motion, uv, int2(width, height))) return finished(current, nearest);
    // Video the frames before left where no card is drawn around the pixel now is clipped to
    // none, so it is not read.
    float4 kept_video = any_video_around ? history_at({FINISH_VIDEO_HISTORY_BINDING}, uv, picture_size) : 0.0;
    SetAndVideo kept = taken_apart(history_at({FINISH_HISTORY_BINDING}, uv, picture_size), kept_video);
    // The box is widened where the point barely moved, so a gap thinner than a pixel, which the
    // jitter hits in some frames and misses in others, settles instead of flickering; it is at
    // its tightest from two pixels of motion.
    float moved = length(motion);
    // Just past a bright edge, some of the jitter's frames draw the light beside the pixel and some
    // draw none around it, which would throw away what the others gathered. Where the point stands
    // still the box takes in the ring one pixel farther out, whose light no frame misses. What moves
    // there is left out: the box would keep the light it left here as an outline beside it.
    if (moved == 0.0) {{
        for (int out_there = 0; out_there < 9; out_there++) {{
            if (out_there == 4) continue;
            int2 at = pixel + 2 * int2(out_there % 3 - 1, out_there / 3 - 1);
            at = clamp(at, int2(0, 0), int2(width, height) - 1);
            if (length({FINISH_MOTION_BINDING}.Load(int3(at, 0)).xy) >= STANDS_STILL_WITHIN) continue;
            float video_share = saturate({FINISH_SHOWN_BINDING}.Load(int3(at, 0)).r);
            // A card's video none of which is drawn around the pixel is not the set's light.
            if (video_share > 0.0 && !any_video_around) continue;
            SetAndVideo there = drawn_at(at, video_share, any_video_around);
            spread_over(set_spread, there.set);
            if (any_video_around) spread_over(video_spread, there.video);
        }}
    }}
    float widening = lerp(STILL_WIDENING, 1.0, saturate(moved / 2.0));
    float still_right = REBUILDS && moved == 0.0 && !any_video_around
        ? how_well_the_history_foretold(pixel, int2(width, height)) : 0.0;
    kept.set = lerp(clipped(kept.set, set_spread, widening), kept.set, still_right);
    if (any_video_around) kept.video = clipped(kept.video, video_spread, widening);
    // A camera card's video, live, takes none of the frames before.
    float current_share = lerp(1.0 - kept_share, 1.0, here.video.a);
    if (REBUILDS && here.video.a <= 0.0) {{
        current.set = within.set / max(within_weight, 1e-6);
        current.video = within.video / max(within_weight, 1e-6);
        current_share *= nearest_drawn;
    }}
    float current_weight = current_share / (1.0 + brightness(current.set.rgb + current.video.rgb) * exposure);
    float kept_weight = (1.0 - current_share) / (1.0 + brightness(kept.set.rgb + kept.video.rgb) * exposure);
    float total_weight = max(current_weight + kept_weight, 1e-6);
    SetAndVideo blended;
    blended.set = (current.set * current_weight + kept.set * kept_weight) / total_weight;
    blended.video = (current.video * current_weight + kept.video * kept_weight) / total_weight;
    return finished(blended, nearest);
}}
"""
ANTI_ALIASING_FRAGMENT_SLANG = _ANTI_ALIASING_SLANG.replace("IT_REBUILDS", "false")
#: The same, rebuilding the picture's size from a scene drawn smaller.
REBUILDING_FRAGMENT_SLANG = _ANTI_ALIASING_SLANG.replace("IT_REBUILDS", "true")

#: Hands on the scene's nearness and motion, drawn smaller, at the picture's size: of each pixel the
#: one it lies in, its motion in the picture's pixels.
ENLARGING_FRAGMENT_SLANG = """
[[vk::binding(0, 0)]] Sampler2D enlarged_nearness;
[[vk::binding(1, 0)]] Sampler2D enlarged_motion;
[[vk::push_constant]] ConstantBuffer<float4> picture_size;

struct Enlarged {
    float nearness : SV_Target0;
    float2 motion : SV_Target1;
};

Enlarged main(float4 position : SV_Position) {
    uint width, height;
    enlarged_nearness.GetDimensions(width, height);
    float2 size = float2(float(width), float(height));
    int3 at = int3(min(int2(position.xy / picture_size.xy * size), int2(width, height) - 1), 0);
    Enlarged enlarged;
    enlarged.nearness = enlarged_nearness.Load(at).r;
    enlarged.motion = enlarged_motion.Load(at).xy * picture_size.xy / size;
    return enlarged;
}
"""
ENLARGED_NEARNESS = "enlarged nearness"


class PictureFinish:
    """The anti-aliasing's kernel, and the pictures the frame program holds for it: the temporal
    histories it draws into, and the frame before's finished light while the picture is not
    anti-aliased and a pass reads it."""

    #: The parts of the frame its pictures belong to, which a refusal of them names.
    ANTI_ALIASING = "anti-aliasing"
    LIGHT_KEPT_PART = "reflections and bounced light, which read the frame before's light,"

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
            (HDR_COLOR_FORMAT, VIDEO_LIGHT_FORMAT, DEPTH_TEXTURE_FORMAT),
        )
        self.rebuilding_kernel = kernel(
            "scene-render-rebuilding",
            REBUILDING_FRAGMENT_SLANG,
            ANTI_ALIASING_PUSH_CONSTANT_FORMAT,
            (HDR_COLOR_FORMAT, VIDEO_LIGHT_FORMAT, DEPTH_TEXTURE_FORMAT),
        )
        self.enlarging_kernel = kernel(
            "scene-render-enlarging", ENLARGING_FRAGMENT_SLANG, "<4f", (DEPTH_TEXTURE_FORMAT, MOTION_FORMAT)
        )
        self.enlarged_nearness = ProgramTexture(
            ENLARGED_NEARNESS, DEPTH_TEXTURE_FORMAT, tuple(DEPTH_DRAWN_USAGE), of_the_picture=True
        )
        # The picture's extent and the share of it the scene was last asked to be drawn at, and those the
        # engine could not hold the rebuilding of.
        self._asked: "tuple[tuple[int, int], float] | None" = None
        self._not_rebuilt: "tuple[tuple[int, int], float] | None" = None
        #: The share of the picture's size the scene is drawn at, each way.
        self.drawn_share = 1.0
        self.sharpening = Sharpening(gpu)
        usage = tuple(DRAWN_AND_READ_USAGE)
        self.history = ProgramTexture(HISTORY, HDR_COLOR_FORMAT, usage, history=True, of_the_picture=True)
        self.video_history = ProgramTexture(VIDEO_HISTORY, VIDEO_LIGHT_FORMAT, usage, history=True, of_the_picture=True)
        self.nearness_history = ProgramTexture(
            NEARNESS_HISTORY, DEPTH_TEXTURE_FORMAT, usage, history=True, of_the_picture=True
        )
        # Held by the node, not the program: one texture, read before this frame's light is
        # copied into it.
        self.light_kept = PassTargets(LIGHT_KEPT_TARGETS)
        # The view the frame before was drawn through, `None` while there is no frame before to
        # blend with, and the extent the history it drew is held at.
        self._viewed_before: Any = None
        self._history_extent: "tuple[Any, Any] | None" = None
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

    def extent_drawn(self, picture: "tuple[int, int]", share: float) -> "tuple[int, int]":
        """How many pixels the scene is drawn at for a `picture`, at `share` of its size each way:
        all of them where the engine could not hold what rebuilding it takes."""
        self._asked = (picture, share)
        if self._not_rebuilt != self._asked:
            self._not_rebuilt = None
        self.drawn_share = share if self._not_rebuilt is None else 1.0
        if self.drawn_share >= 1.0:
            return picture
        return max(round(picture[0] * share), 1), max(round(picture[1] * share), 1)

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
            if self.drawn_share < 1.0:
                self._not_rebuilt = self._asked
            self.turned_off_anti_aliasing()

    def anti_aliasing_passes(
        self,
        drawn: ProgramTargets,
        extent: "tuple[int, int]",
        view: Any,
        exposure: float,
        motion: Any,
        goes_on: bool,
        picture_extent: "tuple[int, int] | None" = None,
    ) -> "tuple[list[FramePass], FinishedLight]":
        """The anti-aliasing of the light the color pass draws into `drawn` through
        `color_view(view, …)`, sharpened, and the light and video it leaves for the passes after. The frames
        before are found by `motion`, how each pixel moved since the last one, and forgotten where
        this frame does not go on from it, as `goes_on` says. Where the picture is of another
        `picture_extent` than the scene is drawn at, it is rebuilt at that."""
        if self._history_extent != (extent, picture_extent):
            # Pictures held afresh hold nothing of the frames before.
            self._viewed_before = None
            self._history_extent = (extent, picture_extent)
        self._goes_on = goes_on
        self._jitter = jitter_of(self._frame, jitter_phases_of(self.drawn_share))
        kept_share = 1.0 - CURRENT_SHARE if goes_on and self._viewed_before is not None else 0.0
        constants = anti_aliasing_push_constants(kept_share, exposure, self._jitter, view[3], view[4])
        self._planned = view
        light, video = self.history.current, self.video_history.current
        return [
            FramePass(
                "anti-aliasing",
                self.anti_aliasing_kernel if picture_extent is None else self.rebuilding_kernel,
                {
                    "bindings": {
                        FINISH_LIGHT_BINDING: drawn[HDR_COLOR],
                        FINISH_HISTORY_BINDING: self.history.previous,
                        FINISH_NEARNESS_BINDING: drawn[NEARNESS],
                        FINISH_SHOWN_BINDING: drawn[SHOWN_AS_IT_ARRIVES],
                        FINISH_VIDEO_BINDING: drawn[VIDEO_LIGHT],
                        FINISH_VIDEO_HISTORY_BINDING: self.video_history.previous,
                        FINISH_MOTION_BINDING: motion,
                        FINISH_SURFACE_MOTION_BINDING: drawn[SURFACE_MOTION],
                        FINISH_NEARNESS_BEFORE_BINDING: self.nearness_history.previous,
                    },
                    "color_targets": [light, video, self.nearness_history.current],
                    "extent": ExtentOf(of_the_picture=True),
                    "vertex_count": 3,
                    "push_constants": PerFrame(constants),
                },
            ),
            self.sharpening.of(light, video, exposure),
        ], FinishedLight(self.sharpening.light, video, video, video_share_in_alpha=True)

    def enlarging_pass(self, nearness: Any, motion: Any, handed_on: Any, picture_extent: "tuple[int, int]") -> FramePass:
        """The pass drawing `nearness` into `self.enlarged_nearness` and `motion` into `handed_on`,
        both of a scene drawn smaller, at `picture_extent`."""
        return FramePass(
            "depth and normals",
            self.enlarging_kernel,
            {
                "bindings": {"enlarged_nearness": nearness, "enlarged_motion": motion},
                "color_targets": [self.enlarged_nearness, handed_on],
                "extent": ExtentOf(of_the_picture=True),
                "vertex_count": 3,
                "push_constants": struct.pack("<4f", *map(float, picture_extent), 0.0, 0.0),
            },
        )

    @property
    def anti_aliasing_textures(self) -> "tuple[ProgramTexture, ...]":
        """Every texture the anti-aliasing draws into."""
        return self.history, self.video_history, self.nearness_history, self.sharpening.light, self.enlarged_nearness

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
        self._frame = 0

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
