# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The passes Scene Render draws a picture with, submitted together: the scene's depth and
normals, its light into a 16-bit float target, and the tone map that turns that light into the
8-bit sRGB picture handed on.

A frame is a list of `FramePass`es drawn in order, so a pass is added by putting it in the list
at its place, without touching the others. Each reports the time the GPU spent on it under its
name.
"""

from __future__ import annotations

import struct
import time
from dataclasses import dataclass
from typing import Any, Sequence

import numpy

from tatolab.sdk import RuntimeContextLimitedAccess

from .scene_render_frame_program import ExtentOf, PerFrame, ProgramTexture, plainly
from .scene_render_pass_names import timing_of_the_pass
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG

#: The light reaching the camera, linear and unscaled by exposure: values past 1 are kept for the
#: tone map to roll off.
HDR_COLOR_FORMAT = "rgba16_float"
#: How much of each pixel is a camera card's or background's video, shown as it arrives rather
#: than tone mapped, in red, with the coverage the color pass blends by in alpha.
SHOWN_AS_IT_ARRIVES_FORMAT = "rgba8_unorm"
#: That share as Scene Render hands it on, after anti-aliasing, for the nodes that finish its
#: scene-linear picture.
VIDEO_MASK_FORMAT = "r8_unorm"
#: The light of that video, linear and premultiplied by coverage as the light is, which the passes
#: after the color pass take out of the light to keep the set's light apart from it.
VIDEO_LIGHT_FORMAT = "rgba16_float"
#: Each pixel's surface normal in world space, facing the eye, with the roughness its reflection
#: is read by in alpha, for the passes that shade from the scene's shape. A glowing surface's is
#: -1 less its roughness, which `SURFACE_ALPHA_SLANG` reads, so a pass may tell a lamp from a highlight,
#: -3 less it for one a rect or disk light stands on, which already lights the scene for it, and -5
#: less it for one `scene_render_glowing_objects` works out the light of. One a light stands on that glows
#: with an image is -7 less it: its reflection shows the image, and its light's gives way.
NORMALS_FORMAT = "rgba16_float"
SURFACE_ALPHA_SLANG = """
bool glows(float surface_alpha) { return surface_alpha < 0.0; }
bool shows_its_own_picture(float surface_alpha) { return surface_alpha < -6.5; }
bool is_lit_for(float surface_alpha) {
    return (surface_alpha < -2.5 && surface_alpha > -4.5) || shows_its_own_picture(surface_alpha);
}
bool is_told_apart(float surface_alpha) { return surface_alpha < -4.5 && !shows_its_own_picture(surface_alpha); }
float roughness_held(float surface_alpha) {
    if (shows_its_own_picture(surface_alpha)) return -7.0 - surface_alpha;
    if (is_told_apart(surface_alpha)) return -5.0 - surface_alpha;
    return is_lit_for(surface_alpha) ? -3.0 - surface_alpha : glows(surface_alpha) ? -1.0 - surface_alpha : surface_alpha;
}
"""
#: A camera card's video taken back through the inverse of the view the scene-linear picture is
#: shown through: light, premultiplied by coverage as the picture it was read from.
CARD_LIGHT_FORMAT = "rgba16_float"
#: Drawn by one pass and read by a later one.
DRAWN_AND_READ_USAGE = ["render_attachment", "texture_binding"]

#: The bindings the tone map reads the light, the share of it shown as it arrives, that video's
#: light, the set's light around each pixel for the light wrap, and the dome's image behind the
#: scene through.
HDR_COLOR_BINDING = "hdr_color"
SHOWN_AS_IT_ARRIVES_BINDING = "shown_as_it_arrives"
VIDEO_LIGHT_BINDING = "video_light"
LIGHT_WRAP_BINDING = "light_wrap"
BACKDROP_BINDING = "backdrop"
#: The binding the scene-linear tone map reads a camera card's light through, taken back through
#: the view; the SDR tone map declares none.
CARD_LIGHT_BINDING = "card_light"

#: `float exposure; float share_in_video_alpha; float light_wrap_strength; float
#: card_through_the_view; float4 backdrop_radiance; float4 ray[3];`, little-endian: 1 where the
#: video's share of each pixel is read from the video's alpha rather than the share shown as it
#: arrives, the backdrop's radiance in rgb, and the way a pixel's ray runs at the picture's center
#: and for a step of 1 along clip x and along clip y, each in xyz.
TONE_MAP_PUSH_CONSTANT_FORMAT = "<20f"
#: The brightest a 16-bit float holds, short of its largest: brighter light is drawn as this.
HDR_BRIGHTEST = 60000.0

#: The largest finite 32-bit float.
FLOAT32_LARGEST = float(numpy.finfo(numpy.float32).max)

#: The set's share of a pixel a card is drawn over, below which the set's light is laid over the
#: video as light over nothing, more of it the less share is left: light with no share of its own,
#: as clear glass's reflection, then still shows over a card, with no step where the share runs out.
SET_SHARE_LIGHT_OVER_FADES_IN_BELOW = 0.01

#: The tone map's mapping of one pixel's light, taken apart into the set's and a card's video.
SET_AND_VIDEO_MAPPED_SLANG = f"""
// A pixel's `light`, premultiplied by its coverage in alpha, mapped for the picture apart from its
// coverage: the set's light, the light less `video_premultiplied`, tone mapped by `exposure` on
// the set's own share of the pixel, and the video, `video_share` of the pixel, passed through as
// it arrives with `wrap` screened over it. Where a card leaves the set almost no share, its light
// is laid over as light over nothing.
float3 set_and_video_mapped(float4 light, float3 video_premultiplied, float video_share, float3 wrap,
                            float exposure) {{
    float coverage = light.a;
    float set_share = max(coverage - video_share, 0.0);
    float3 set_premultiplied = max(light.rgb - video_premultiplied, 0.0);
    float3 over = float3(0.0, 0.0, 0.0);
    if (video_share > 0.0) {{
        over = set_premultiplied * saturate(1.0 - set_share / {SET_SHARE_LIGHT_OVER_FADES_IN_BELOW!r});
    }}
    float3 set = set_share > 1e-4 ? (set_premultiplied - over) / set_share : float3(0.0, 0.0, 0.0);
    float3 exposed = min(max(set * exposure, 0.0), {HDR_BRIGHTEST});
    float3 video = video_share > 1e-4 ? video_premultiplied / video_share : float3(0.0, 0.0, 0.0);
    video = video + wrap - saturate(video) * wrap;
    float3 mapped = lerp(pbr_neutral(exposed), video, saturate(video_share / coverage));
    return mapped + pbr_neutral(min(over * exposure, {HDR_BRIGHTEST})) / coverage;
}}
"""

#: The tone map: the dome's image laid behind what the color pass left uncovered, seen along each
#: pixel's ray, then exposure, then the Khronos PBR Neutral curve, which leaves colors up to 0.76
#: as they are and rolls brighter ones off towards white, keeping their hue, then sRGB encoding.
#: Video is shown as it arrives, with the set's light around it, tone mapped, screened over its
#: edge by the light wrap's strength. Where a card's edge covers part of a pixel, the set's light,
#: the light less the video's, is tone mapped on its own share of the pixel and the video passes
#: through on its own. Color is unpremultiplied around the curve, so an edge the color pass
#: blended over transparent black keeps its coverage.
TONE_MAP_FRAGMENT_SLANG = f"""
struct ToneMapPushConstants {{
    float exposure;
    float share_in_video_alpha;
    float light_wrap_strength;
    float card_through_the_view;
    float4 backdrop_radiance;
    float4 ray[3];
}};
[[vk::push_constant]] ConstantBuffer<ToneMapPushConstants> tone_map;

[[vk::binding(0, 0)]] Sampler2D {HDR_COLOR_BINDING};
[[vk::binding(1, 0)]] Sampler2D {SHOWN_AS_IT_ARRIVES_BINDING};
[[vk::binding(3, 0)]] Sampler2D {LIGHT_WRAP_BINDING};
[[vk::binding(4, 0)]] SamplerCube {BACKDROP_BINDING};
[[vk::binding(6, 0)]] Sampler2D {VIDEO_LIGHT_BINDING};

// Whether the picture is handed on scene-linear, for an output transform to take to a display:
// then the curve and the encoding leave the light as it is.
static const bool SCENE_LINEAR = THE_SCENE_LINEAR;

THE_CARD_LIGHT_READ

float3 pbr_neutral(float3 color) {{
    if (SCENE_LINEAR) return color;
    const float start_compression = 0.8 - 0.04;
    const float desaturation = 0.15;
    float darkest = min(color.r, min(color.g, color.b));
    float offset = darkest < 0.08 ? darkest - 6.25 * darkest * darkest : 0.04;
    color -= offset;
    float peak = max(color.r, max(color.g, color.b));
    if (peak < start_compression) return color;
    const float d = 1.0 - start_compression;
    float new_peak = 1.0 - d * d / (peak + d - start_compression);
    color *= new_peak / peak;
    float g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return lerp(color, float3(new_peak, new_peak, new_peak), g);
}}

{SET_AND_VIDEO_MAPPED_SLANG}

float linear_to_srgb(float c) {{
    // Light past what Rec.709 holds is kept as the negative channel it is: a card's saturated
    // video taken back through the view needs it to come out of the view as it arrived. The
    // set's light is never negative.
    if (SCENE_LINEAR) return c;
    c = saturate(c);
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}}

// The picture's pixel at `position`, and how much of it is a camera card's or background's video.
float4 picture_at(float4 position, out float video_share) {{
    video_share = 0.0;
    int3 at = int3(int2(position.xy), 0);
    float4 light = {HDR_COLOR_BINDING}.Load(at);
    float coverage = light.a;
    uint picture_width, picture_height;
    {HDR_COLOR_BINDING}.GetDimensions(picture_width, picture_height);
    float2 uv = position.xy / float2(float(picture_width), float(picture_height));
    if (coverage < 1.0 && any(tone_map.backdrop_radiance.rgb > 0.0)) {{
        // The dome's image along this pixel's ray, behind what the color pass drew over it.
        float2 across = uv * 2.0 - 1.0;
        float3 ray = normalize(tone_map.ray[0].xyz + across.x * tone_map.ray[1].xyz + across.y * tone_map.ray[2].xyz);
        float3 behind = {BACKDROP_BINDING}.SampleLevel(ray, 0.0).rgb * tone_map.backdrop_radiance.rgb;
        light = float4(light.rgb + min(behind, {HDR_BRIGHTEST}) * (1.0 - coverage), 1.0);
        coverage = 1.0;
    }}
    if (coverage <= 0.0) {{
        // Over transparent black, clear glass's reflection is drawn as much as it shows, as
        // light over nothing.
        float3 alone = pbr_neutral(min(max(light.rgb * tone_map.exposure, 0.0), {HDR_BRIGHTEST}));
        float shows = saturate(max(alone.r, max(alone.g, alone.b)));
        if (shows <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
        alone /= shows;
        return float4(linear_to_srgb(alone.r) * shows, linear_to_srgb(alone.g) * shows,
                      linear_to_srgb(alone.b) * shows, shows);
    }}
    float4 video_drawn = {VIDEO_LIGHT_BINDING}.Load(at);
    video_share = saturate(tone_map.share_in_video_alpha > 0.0
        ? video_drawn.a : {SHOWN_AS_IT_ARRIVES_BINDING}.Load(at).r);
    float shown_as_it_arrives = saturate(video_share / coverage);
    float3 wrap = float3(0.0, 0.0, 0.0);
    if (tone_map.light_wrap_strength > 0.0 && shown_as_it_arrives > 0.0) {{
        // The set's light around the pixel, its video left out, already weighed by how much of
        // the set lies around it: nothing inside the card, most along its edge.
        float3 spilled = {LIGHT_WRAP_BINDING}.SampleLevel(uv, 0).rgb * tone_map.light_wrap_strength;
        wrap = saturate(pbr_neutral(min(max(spilled * tone_map.exposure, 0.0), {HDR_BRIGHTEST})));
    }}
    float3 mapped = set_and_video_mapped(float4(light.rgb, coverage), max(video_drawn.rgb, 0.0), video_share, wrap,
                                         tone_map.exposure);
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

THE_ENTRY_POINT
"""


@dataclass(frozen=True)
class Backdrop:
    """The dome's image the tone map lays behind the scene: its cube, the radiance it is scaled
    by, none where there is no image, and the way a pixel's ray runs at the picture's center and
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
    light_wrap_strength: float = 0.0,
    backdrop: "Backdrop | None" = None,
    card_through_the_view: bool = False,
    share_in_video_alpha: bool = False,
) -> bytes:
    """The block the tone map reads: `exposure` and `light_wrap_strength`, each the brightest a
    32-bit float holds where it is larger, whether the video's share of each pixel is in the
    video's alpha, whether the scene-linear tone map reads a card's light taken through the view,
    and what lays `backdrop` behind the scene."""
    return struct.pack(
        TONE_MAP_PUSH_CONSTANT_FORMAT,
        min(max(exposure, 0.0), FLOAT32_LARGEST),
        1.0 if share_in_video_alpha else 0.0,
        min(max(light_wrap_strength, 0.0), FLOAT32_LARGEST),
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


#: The SDR tone map's entry point, which draws the picture alone.
_PICTURE_ENTRY_POINT = """
float4 main(float4 position : SV_Position) : SV_Target0 {
    float video_share;
    return picture_at(position, video_share);
}
"""
#: The scene-linear tone map's, which draws the video mask beside its picture.
_PICTURE_AND_VIDEO_MASK_ENTRY_POINT = """
struct PictureAndVideoMask {
    float4 picture : SV_Target0;
    float4 video_mask : SV_Target1;
};

PictureAndVideoMask main(float4 position : SV_Position) {
    PictureAndVideoMask drawn;
    float video_share;
    drawn.picture = picture_at(position, video_share);
    drawn.video_mask = float4(video_share, 0.0, 0.0, 1.0);
    return drawn;
}
"""


def create_tone_map_kernel(gpu: Any, output_format: str, scene_linear: bool = False) -> Any:
    """The tone map's kernel, drawing into a target of `output_format`; `scene_linear`, the pass
    laying in the backdrop and light wrap alike but handing the light on as it is, neither
    tone mapped nor encoded, for a float target, and drawing the video mask into a second one."""
    return gpu.create_graphics_kernel(
        color_attachment_formats=[output_format, VIDEO_MASK_FORMAT] if scene_linear else [output_format],
        vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
        fragment_source=TONE_MAP_FRAGMENT_SLANG.replace("THE_SCENE_LINEAR", "true" if scene_linear else "false")
        .replace("THE_CARD_LIGHT_READ", _SCENE_LINEAR_CARD_LIGHT_READ if scene_linear else _NO_CARD_LIGHT_READ)
        .replace("THE_ENTRY_POINT", _PICTURE_AND_VIDEO_MASK_ENTRY_POINT if scene_linear else _PICTURE_ENTRY_POINT),
        push_constant_size=struct.calcsize(TONE_MAP_PUSH_CONSTANT_FORMAT),
        label="scene-render-scene-linear" if scene_linear else "scene-render-tone-map",
    )


@dataclass(frozen=True)
class FinishedLight:
    """The light the passes after the color pass read, and the camera cards' video in it: the
    light, the video's light, and the picture holding the video's share of each pixel, in its
    alpha where `video_share_in_alpha` and in red otherwise."""

    light: Any
    video: Any
    video_share: Any
    video_share_in_alpha: bool = False

    @staticmethod
    def drawn_into(targets: "PassTargets | ProgramTargets") -> "FinishedLight":
        """The light, video and share the color pass drew into `targets`, as it drew them."""
        return FinishedLight(targets[HDR_COLOR], targets[VIDEO_LIGHT], targets[SHOWN_AS_IT_ARRIVES])


@dataclass(frozen=True)
class FramePass:
    """One pass of a frame: the timing it reports under, its kernel, and what it draws with,
    as `PassList.draw` takes it after the kernel, with what changes from frame to frame marked
    as `scene_render_frame_program` marks it; run while the flag `enabled_by` is on where it
    names one. Without a kernel it is a build of a scene's meshes again, and its arguments are
    what `PassList.build_meshes_again` takes."""

    name: str
    kernel: Any
    arguments: "dict[str, Any]"
    enabled_by: "str | None" = None


def tone_map_pass(
    kernel: Any,
    picture: Any,
    extent: "tuple[int, int] | ExtentOf",
    exposure: float,
    finished: "tuple[FinishedLight, Any, float]",
    backdrop: Backdrop,
) -> FramePass:
    """The pass tone mapping the light into `picture`, as `finished` holds it: the light and
    video after anti-aliasing, or the color pass's own, and the set's light around each pixel and the strength the light wrap screens it over a
    card's edge by, with `backdrop` laid behind what it leaves uncovered."""
    finished_light, around, light_wrap_strength = finished
    return FramePass(
        "tone map",
        kernel,
        {
            "bindings": {
                HDR_COLOR_BINDING: finished_light.light,
                SHOWN_AS_IT_ARRIVES_BINDING: finished_light.video_share,
                VIDEO_LIGHT_BINDING: finished_light.video,
                LIGHT_WRAP_BINDING: around,
                BACKDROP_BINDING: backdrop.cube,
            },
            "color_targets": [picture],
            "extent": extent,
            "vertex_count": 3,
            "push_constants": PerFrame(
                tone_map_push_constants(
                    exposure,
                    light_wrap_strength,
                    backdrop,
                    share_in_video_alpha=finished_light.video_share_in_alpha,
                )
            ),
        },
    )


def scene_linear_tone_map_pass(
    kernel: Any, tone_mapped: FramePass, picture: Any, video_mask: Any, card_light: Any
) -> FramePass:
    """The scene-linear picture's pass into `picture`, and the camera cards' and backgrounds'
    share of each of its pixels into `video_mask`, drawn as `tone_mapped` draws Scene
    Render's own picture: with a card's video read from `card_light`, the video taken through
    the inverse of the view, where it is drawn this frame, or decoded to light where it is
    `None`."""
    arguments = tone_mapped.arguments
    values = list(struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, arguments["push_constants"].data))
    values[3] = 0.0 if card_light is None else 1.0
    return FramePass(
        "tone map",
        kernel,
        {
            **arguments,
            "bindings": {
                **arguments["bindings"],
                # Bound either way; read only when a card's light is drawn this frame.
                CARD_LIGHT_BINDING: arguments["bindings"][HDR_COLOR_BINDING] if card_light is None else card_light,
            },
            "color_targets": [picture, video_mask],
            "push_constants": PerFrame(struct.pack(TONE_MAP_PUSH_CONSTANT_FORMAT, *values)),
        },
    )


#: The timing Scene Render reports how long its frame's submission waited on the GPU under.
GPU_WAIT_TIMING = "gpu wait"


@dataclass(frozen=True)
class PassesDrawn:
    """How one submission of a frame's passes went: how long the batch took to build here and
    spent on the wire; the engine's decode, resolution and CPU time up to the submission, its
    wait on the GPU after it and the rest of its handling. A submission returns once the
    engine's queue has it, so the GPU's times are those of the latest earlier submission of
    reported passes whose times arrived with it: the GPU's time on each of its passes, by its
    name, empty where none arrived or the GPU's queue writes no timestamps, and on its whole
    submission. A time the engine did not say is `None`."""

    gpu_time_of_each_pass: "list[tuple[str, float]]"
    cpu_ms_through_the_submit: "float | None" = None
    gpu_wait_ms: "float | None" = None
    building_ms: "float | None" = None
    wire_ms: "float | None" = None
    parent_decode_ms: "float | None" = None
    binding_resolution_ms: "float | None" = None
    gpu_execution_ms: "float | None" = None
    parent_other_ms: "float | None" = None
    #: When the batch's request left for the engine and its reply came back, on the engine's
    #: monotonic clock.
    submission_began_ns: "int | None" = None
    submission_ended_ns: "int | None" = None
    #: When the batch was opened, a `time.perf_counter()`.
    opened_at: "float | None" = None
    #: A diagnostic: the bytes the engine had read from this node's socket when it answered a
    #: frame of the frame program, counted from the node's start; `None` for a pass list.
    bytes_the_engine_read_from_this_helper: "int | None" = None
    #: Of those, the bytes of the requests the node waited on an answer to, its log records
    #: left out.
    bytes_of_the_requests_the_engine_read_from_this_helper: "int | None" = None
    #: How long the engine blocked on the GPU's work for this node since the frame before, this
    #: frame's submission and every other request among it; `None` for a pass list.
    host_waits_on_gpu_work_ms: "float | None" = None
    #: Of that, how long it blocked on this frame's own submission; `None` for a pass list.
    host_waits_on_gpu_work_in_the_submission_ms: "float | None" = None
    #: How many of the node's frames were on the GPU when this one was answered; `None` for a
    #: pass list.
    frames_in_flight: "int | None" = None
    #: The frame program's count of this frame, which a frame dropped or refused takes one of too;
    #: `None` for a pass list.
    frame_program_tick: "int | None" = None
    #: A diagnostic: the epoch of the frame program the frame ran, which rises by one each time
    #: the program is declared again; `None` for a pass list.
    frame_program_epoch: "int | None" = None
    #: A diagnostic: the bytes of the per-frame values the frame laid out in its delta's arena;
    #: `None` for a pass list.
    frame_program_value_bytes: "int | None" = None
    #: How many passes of the submission the GPU's times are of have none, so the times of its
    #: passes add up to less than the whole.
    passes_without_a_gpu_time: int = 0
    #: The GPU's time on each other earlier frame of the frame program whose times arrived with
    #: this one, the older ones, which come together when frames complete faster than one an
    #: answer; empty for a pass list.
    gpu_ms_of_the_frames_before_the_latest: "tuple[float, ...]" = ()

    @property
    def gpu_ms_of_the_latest_frame(self) -> "float | None":
        """The GPU's time on the passes the times are of."""
        return gpu_ms_of_the_passes(
            self.gpu_time_of_each_pass, self.passes_without_a_gpu_time, self.gpu_execution_ms
        )


def gpu_ms_of_the_passes(
    gpu_time_of_each_pass: "list[tuple[str, float]]",
    passes_without_a_time: int,
    gpu_execution_ms: "float | None",
) -> "float | None":
    """The GPU's time on a submission's passes added up, or on its whole submission where some
    of them have no time; `None` where none arrived."""
    if passes_without_a_time and gpu_execution_ms is not None:
        return gpu_execution_ms
    if not gpu_time_of_each_pass:
        return None
    return sum(milliseconds for _, milliseconds in gpu_time_of_each_pass)


#: The most submissions a `PassTimesArrivingLater` awaits the GPU times of.
MOST_SUBMISSIONS_AWAITING_THEIR_GPU_TIMES = 16

#: The name of the copy landing a card's video ahead of the frame's passes, and of the copy
#: carrying a frame's picture out after them, each timed as a pass of its own.
CARD_LANDING_COPY = "card landing"
COPY_OUT = "copy out"


class PassTimesArrivingLater:
    """The batch numbers of the submissions whose GPU times are reported, until a later
    submission's reply carries their times, each pass's by its name; and the latest times arrived
    since they were last taken. A batch's GPU times arrive with a later batch's reply, which may
    be one whose own passes are not reported, so every submission of a node hands over what
    arrived with it."""

    def __init__(self) -> None:
        self._awaiting: "set[int]" = set()
        self._arrived: "tuple[list[tuple[str, float]], float | None] | None" = None

    def hand_over(self, frame: Any, reported: bool) -> None:
        """Await `frame`'s own times where they are `reported`, then keep the times `frame`'s
        reply carries for a submission of reported passes: a submission the engine waited on
        carries its own times in its own reply. At most `MOST_SUBMISSIONS_AWAITING_THEIR_GPU_TIMES`
        are awaited, the oldest let go of first, as one whose times never arrive."""
        if reported and frame.batch_number is not None:
            self._awaiting.add(frame.batch_number)
        while len(self._awaiting) > MOST_SUBMISSIONS_AWAITING_THEIR_GPU_TIMES:
            self._awaiting.discard(min(self._awaiting))
        for completed in frame.gpu_times_of_completed_batches:
            if completed.batch_number not in self._awaiting:
                continue
            self._awaiting.discard(completed.batch_number)
            times = completed.gpu_time_of_each_pass
            self._arrived = ([] if times is None else list(times), completed.gpu_execution_ms)

    def take_the_arrived(self) -> "tuple[list[tuple[str, float]], float | None]":
        """The GPU's time on each pass of the latest submission of reported passes whose times
        arrived since the last take, by name, and on its whole submission; nothing when none
        did."""
        arrived, self._arrived = self._arrived, None
        return ([], None) if arrived is None else arrived


def draw_the_passes(
    gpu: Any,
    passes: Sequence[FramePass],
    pass_times: "PassTimesArrivingLater | None" = None,
    *,
    times_reported: bool = True,
) -> PassesDrawn:
    """Draw `passes` in order as one pass list, handing back how it went. The GPU times its reply
    carries, each pass's by its name, are handed over to `pass_times`; unless `times_reported` is
    false, it hands back the times of reported passes arrived so far."""
    opened_at = time.perf_counter()
    with gpu.pass_list() as frame:
        for each in passes:
            frame.draw(each.kernel, **plainly(each.arguments), name=each.name)
    gpu_time_of_each_pass: "list[tuple[str, float]]" = []
    gpu_execution_ms: "float | None" = None
    if pass_times is not None:
        pass_times.hand_over(frame, times_reported)
        if times_reported:
            gpu_time_of_each_pass, gpu_execution_ms = pass_times.take_the_arrived()
    return PassesDrawn(
        gpu_time_of_each_pass,
        frame.cpu_ms_through_the_submit,
        frame.gpu_wait_ms,
        frame.building_ms,
        frame.wire_ms,
        frame.parent_decode_ms,
        frame.binding_resolution_ms,
        gpu_execution_ms,
        frame.parent_other_ms,
        frame.sent_ns,
        frame.returned_ns,
        opened_at,
    )


def passes_drawn_of_a_frame(
    frame: Any, opened_at: float, epoch: "int | None" = None, value_bytes: "int | None" = None
) -> PassesDrawn:
    """How one frame of the frame program went, as `draw_the_passes` answers a pass list: its
    split, as the frame answers it, and the GPU's times on the latest earlier frame whose times
    arrived with it, each pass's by its name, and on its whole submission; the frame was opened
    at `opened_at`, a `time.perf_counter()`, and ran the program's declaration of `epoch` from
    `value_bytes` of per-frame values. The times of the frames before that latest one are kept
    too, each frame's as one figure."""
    arrived = list(frame.gpu_times_of_completed_ticks)
    latest = arrived[-1] if arrived else None
    before_the_latest = (
        gpu_ms_of_the_passes(list(tick.gpu_time_of_each_pass), tick.passes_without_a_time, tick.gpu_execution_ms)
        for tick in arrived[:-1]
    )
    return PassesDrawn(
        [] if latest is None else list(latest.gpu_time_of_each_pass),
        frame.cpu_ms_through_the_submit,
        frame.gpu_wait_ms,
        frame.building_ms,
        frame.wire_ms,
        frame.parent_decode_ms,
        frame.binding_resolution_ms,
        None if latest is None else latest.gpu_execution_ms,
        frame.parent_other_ms,
        frame.sent_ns,
        frame.returned_ns,
        opened_at,
        frame.bytes_the_engine_read_from_this_helper,
        frame.bytes_of_the_requests_the_engine_read_from_this_helper,
        host_waits_on_gpu_work_ms=frame.host_waits_on_gpu_work_ms,
        host_waits_on_gpu_work_in_the_submission_ms=frame.host_waits_on_gpu_work_in_the_submission_ms,
        frames_in_flight=frame.frames_in_flight,
        frame_program_tick=frame.tick,
        frame_program_epoch=epoch,
        frame_program_value_bytes=value_bytes,
        passes_without_a_gpu_time=0 if latest is None else latest.passes_without_a_time,
        gpu_ms_of_the_frames_before_the_latest=tuple(ms for ms in before_the_latest if ms is not None),
    )


def report_the_passes(ctx: RuntimeContextLimitedAccess, drawn: PassesDrawn) -> None:
    """Report each pass's GPU time as a timing under its name, the times of passes of one name
    added together as those of the surfaces are, and the submission's wait on the GPU as `GPU_WAIT_TIMING`."""
    totals: "dict[str, float]" = {}
    for name, milliseconds in drawn.gpu_time_of_each_pass:
        timing = timing_of_the_pass(name)
        totals[timing] = totals.get(timing, 0.0) + milliseconds
    for name, milliseconds in totals.items():
        ctx.report_timing(name, milliseconds)
    if drawn.gpu_wait_ms is not None:
        ctx.report_timing(GPU_WAIT_TIMING, drawn.gpu_wait_ms)


#: The names `PassTargets` holds its textures under.
DEPTH_ATTACHMENT = "depth attachment"
NEARNESS = "nearness"
NORMALS = "normals"
SURFACE_MOTION = "surface motion"
HDR_COLOR = "hdr color"
SHOWN_AS_IT_ARRIVES = "shown as it arrives"
VIDEO_LIGHT = "video light"
CARD_LIGHT = "card light"
#: The light so far, copied for the glass drawn over it to show bent.
BEHIND_THE_GLASS = "behind the glass"
#: How much of that light is video shown as it arrives.
SHOWN_BEHIND_THE_GLASS = "shown behind the glass"
#: The nearness of what is drawn but the glass, where some of it hides the depth of what is behind.
NEARNESS_BEHIND_THE_GLASS = "nearness behind the glass"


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
                acquired[name] = gpu.acquire_texture(width, height, texture_format, usage, stays_in_the_node=True)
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


class ProgramTargets:
    """The textures a picture's passes draw into that the frame program holds, all of its extent
    shifted right by `shift`, each under its name in `kinds` with its format and usage, held by
    the program under that name prefixed with `prefix`; those `of_the_picture` names, of the
    picture's extent."""

    def __init__(
        self, kinds: "dict[str, tuple[str, list[str]]]", prefix: str = "", shift: int = 0, of_the_picture: Sequence[str] = ()
    ) -> None:
        self.kinds = kinds
        self.held = {
            name: ProgramTexture(f"{prefix}{name}", texture_format, tuple(usage), shift, of_the_picture=name in of_the_picture)
            for name, (texture_format, usage) in kinds.items()
        }

    def __getitem__(self, name: str) -> ProgramTexture:
        return self.held[name]

    def names(self) -> "list[str]":
        """The name the program holds each texture under."""
        return [texture.name for texture in self.held.values()]
