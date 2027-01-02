# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's ambient occlusion: how much of the sky each pixel's surface sees past the
scene around it, which dims the light a dome or the soft all-around light sends and no other.

Two passes after the depth and normals pass find it. The first scans the horizon around each
pixel along two slices of the hemisphere, as ground-truth ambient occlusion does (Jimenez et al.,
"Practical Real-Time Strategies for Accurate Indirect Occlusion", 2016, as XeGTAO lays it out),
from the surface the depth and normals pass drew. Its slices turn by a fixed 4x4 pattern of the
pixel's place on the picture, never by the frame, so a still scene draws the same occlusion every
frame. The second averages each 4x4 block of pixels that lie at about the same depth, so every
pixel has all thirty-two slices and the pattern does not show. The surfaces read the result
at its pixel, with the multiple bounce of light Jimenez fits by the surface's color.

A project's own shader may stand in for the first pass; the second averages what it finds too.
"""

from __future__ import annotations

import functools
import struct
from typing import Any

import numpy

from tatolab.sdk import log

from .scene_render_frame_program import ExtentOf, PerFrame
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_own_shader import OwnShader, OwnShaderPart
from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    NEARNESS,
    NORMALS,
    FramePass,
    ProgramTargets,
)

#: Each pixel's occlusion in red, 1 where it sees the whole sky, and the depth along the view
#: it was found at in green.
OCCLUSION_FORMAT = "rgba16_float"

AMBIENT_OCCLUSION_DESCRIPTION = (
    "Dim the light the dome and the soft all-around light send where the scene "
    "around a surface hides the sky from it, as in creases and under furniture."
)
#: The names the occlusion's `ProgramTargets` hold it under: as the horizon scan finds it,
#: and averaged over each block.
OCCLUSION_SCANNED = "occlusion scanned"
OCCLUSION = "occlusion"
OCCLUSION_TARGETS = {
    OCCLUSION_SCANNED: (OCCLUSION_FORMAT, DRAWN_AND_READ_USAGE),
    OCCLUSION: (OCCLUSION_FORMAT, DRAWN_AND_READ_USAGE),
}

#: The binding the surfaces read the occlusion through.
AMBIENT_OCCLUSION_BINDING = "ambient_occlusion"
#: The bindings the passes read the depth and normals pass's targets and the scanned occlusion
#: through.
NEARNESS_BINDING = "nearness"
NORMALS_BINDING = "normals"
SCANNED_BINDING = "occlusion_scanned"

#: The farthest, in the scene's units, a surface's horizon is looked for.
OCCLUSION_RADIUS = 0.5
#: How far a surface's horizon is looked for as a share of the length across the box the scene
#: fills, where that is nearer than `OCCLUSION_RADIUS`: what occludes the sky of an object on a
#: table is what stands beside it, not the whole table around it.
OCCLUSION_RADIUS_SHARE_OF_THE_SCENE = 0.05
#: The most pixels across the picture's height the scan reaches, as a share of it, so a surface
#: close to the camera does not read the whole picture.
WIDEST_OCCLUSION_SHARE = 0.08
#: How many slices of the hemisphere one pixel scans, and how many steps along each side.
OCCLUSION_SLICES = 2
OCCLUSION_STEPS = 6

#: `float4 origin, origin_x, origin_y, direction, direction_x, direction_y, extent;`: where each
#: pixel's ray starts and which way it runs, each affine in the pixel's place on the picture
#: from -1 to 1, so the point at depth `d` along the view is `origin + d * direction`; with the
#: radius, the near and far depths, whether the view is a perspective one, the widest scan in
#: pixels in their fourth numbers, and the picture's width and height.
OCCLUSION_PUSH_CONSTANT_FORMAT = "<28f"


def rays_of(view: Any) -> "tuple[numpy.ndarray, numpy.ndarray]":
    """The `origin` and `direction` rows, each three vectors, at the picture's center and for a
    step of 1 along x and along y, of a view as `DrawingTextures.view` hands it back. The depth
    is the one the scene's passes measure: a perspective view's clip w, and an orthographic
    view's clip z from near to far."""
    clip_columns, _, _, near, far, orthographic = view
    return _rays_through(tuple(map(float, numpy.ravel(clip_columns))), near, far, orthographic)


@functools.lru_cache(maxsize=8)
def _rays_through(
    clip_columns: "tuple[float, ...]", near: float, far: float, orthographic: bool
) -> "tuple[numpy.ndarray, numpy.ndarray]":
    """What `rays_of` answers, worked out once for the many passes that read it in a frame."""
    # Each column is the row of the matrix that takes a point, as a column, to one clip number.
    clip = numpy.array(clip_columns, numpy.float64).reshape(4, 4)
    if not orthographic:
        # The clip z is left out: it is the clip w less the near depth, which a 32-bit float loses in a
        # stage far larger.
        unclip = numpy.linalg.inv(clip[[0, 1, 3], :3])
        origins = numpy.array([-unclip @ clip[[0, 1, 3], 3], numpy.zeros(3), numpy.zeros(3)])
        directions = unclip.T[[2, 0, 1]]
        origins.flags.writeable = directions.flags.writeable = False
        return origins, directions
    unclip = numpy.linalg.inv(clip)

    def depth_of(point: "numpy.ndarray") -> float:
        return float(near + (clip @ numpy.append(point, 1.0))[2] * (far - near))

    def ray(x: float, y: float) -> "tuple[numpy.ndarray, numpy.ndarray]":
        points = []
        for z in (0.25, 0.75):
            point = unclip @ numpy.array([x, y, z, 1.0])
            points.append(point[:3] / point[3])
        first, second = points
        direction = (second - first) / (depth_of(second) - depth_of(first))
        return first - depth_of(first) * direction, direction

    center, along_x, along_y = ray(0.0, 0.0), ray(1.0, 0.0), ray(0.0, 1.0)
    origins = numpy.array([center[0], along_x[0] - center[0], along_y[0] - center[0]])
    directions = numpy.array([center[1], along_x[1] - center[1], along_y[1] - center[1]])
    # The same arrays are handed to each.
    origins.flags.writeable = directions.flags.writeable = False
    return origins, directions


def occlusion_radius(bounds: "tuple[tuple[float, float, float], tuple[float, float, float]] | None") -> float:
    """How far a surface's horizon is looked for in a scene filling `bounds`, as
    `DrawingTextures.bounds` hands it back: a share of the length across it, at most
    `OCCLUSION_RADIUS`, and that for a scene of no extent."""
    if bounds is None:
        return OCCLUSION_RADIUS
    across = float(numpy.linalg.norm(numpy.subtract(bounds[1], bounds[0])))
    if not across > 0.0:
        return OCCLUSION_RADIUS
    return min(OCCLUSION_RADIUS, OCCLUSION_RADIUS_SHARE_OF_THE_SCENE * across)


def occlusion_push_constants(view: Any, extent: "tuple[int, int]", radius: float) -> bytes:
    """The block both occlusion passes read for a picture `extent` pixels drawn through `view`,
    each surface's horizon looked for within `radius`."""
    origins, directions = rays_of(view)
    _, _, _, near, far, orthographic = view
    fourths = (
        (radius, near, far),
        (0.0 if orthographic else 1.0, WIDEST_OCCLUSION_SHARE * extent[1], 0.0),
    )
    numbers: "list[float]" = []
    for row, fourth in zip(origins, fourths[0]):
        numbers += [*row, fourth]
    for row, fourth in zip(directions, fourths[1]):
        numbers += [*row, fourth]
    numbers += [float(extent[0]), float(extent[1]), 0.0, 0.0]
    return struct.pack(OCCLUSION_PUSH_CONSTANT_FORMAT, *numbers)


_OCCLUSION_SHARED_SLANG = f"""
struct OcclusionView {{
    float4 origin;
    float4 origin_x;
    float4 origin_y;
    float4 direction;
    float4 direction_x;
    float4 direction_y;
    float4 extent;
}};
[[vk::push_constant]] ConstantBuffer<OcclusionView> seen;

// The depth along the view a nearness stands for, as the depth and normals pass wrote it.
float depth_of(float nearness) {{
    float near = seen.origin_x.w;
    float far = seen.origin_y.w;
    return 1.0 / (nearness * (1.0 / near - 1.0 / far) + 1.0 / far);
}}
"""

#: Where the scene lies at each pixel, and the two pictures of the depth and normals pass.
_THE_SCENE_DRAWN_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {NEARNESS_BINDING};
[[vk::binding(1, 0)]] Sampler2D {NORMALS_BINDING};

// The picture's place of a pixel's center, from -1 to 1.
float2 place_of(float2 pixel) {{
    return (pixel + 0.5) / seen.extent.xy * 2.0 - 1.0;
}}

// The point of the scene drawn at `pixel`, at depth `depth` along the view.
float3 point_at(float2 pixel, float depth) {{
    float2 at = place_of(pixel);
    float3 origin = seen.origin.xyz + at.x * seen.origin_x.xyz + at.y * seen.origin_y.xyz;
    float3 direction = seen.direction.xyz + at.x * seen.direction_x.xyz + at.y * seen.direction_y.xyz;
    return origin + depth * direction;
}}
"""

#: The horizon scan, finding each pixel's occlusion from its slices of the hemisphere.
OCCLUSION_SCAN_FRAGMENT_SLANG = (
    _OCCLUSION_SHARED_SLANG
    + _THE_SCENE_DRAWN_SLANG
    + f"""
static const float PI = 3.14159265;
static const float HALF_PI = 1.57079633;
static const uint SLICES = {OCCLUSION_SLICES}u;
static const uint STEPS = {OCCLUSION_STEPS}u;
// The order a 4x4 block of pixels takes its slices' turn in, so neighbors differ the most.
static const uint BLOCK_ORDER[16] = {{0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u}};

float acos_fast(float x) {{
    float y = abs(x);
    float r = (-0.156583 * y + HALF_PI) * sqrt(1.0 - y);
    return x >= 0.0 ? r : PI - r;
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    // Named apart from the `nearness` binding, which a local of its name would hide below.
    float nearness_here = {NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness_here <= 0.0) return float4(1.0, 0.0, 0.0, 1.0);
    float depth = depth_of(nearness_here);
    float3 p = point_at(float2(pixel), depth);
    float3 n = normalize({NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
    bool perspective = seen.direction.w > 0.5;
    float3 v = perspective ? normalize(seen.origin.xyz - p) : -normalize(seen.direction.xyz);
    // How far the scene moves for a pixel's step across the picture, here.
    float3 step_x = (seen.origin_x.xyz + depth * seen.direction_x.xyz) * (2.0 / seen.extent.x);
    float3 step_y = (seen.origin_y.xyz + depth * seen.direction_y.xyz) * (2.0 / seen.extent.y);
    float radius = seen.origin.w;
    float reach = min(radius / max(length(step_x), 1e-8), seen.direction_x.w);
    if (reach < 1.0) return float4(1.0, depth, 0.0, 1.0);
    // The horizon fades out from 40% short of the radius to the radius, so a distant wall is
    // no horizon.
    float falloff_range = 0.615 * radius;
    float falloff_multiply = -1.0 / falloff_range;
    float falloff_add = (radius - falloff_range) / falloff_range + 1.0;
    uint order = BLOCK_ORDER[(uint(pixel.y) & 3u) * 4u + (uint(pixel.x) & 3u)];
    float shift = float((order * 7u) & 15u) / 16.0 + 1.0 / 32.0;
    float visible = 0.0;
    for (uint slice = 0u; slice < SLICES; slice++) {{
        float angle = (float(order) + 16.0 * float(slice)) / (16.0 * float(SLICES)) * PI;
        float2 across = float2(cos(angle), sin(angle));
        float3 t = across.x * step_x + across.y * step_y;
        float3 along = normalize(t - dot(t, v) * v);
        float3 axis = normalize(cross(along, v));
        float3 projected = n - axis * dot(n, axis);
        float projected_length = length(projected);
        if (projected_length < 1e-4) {{
            visible += 1.0;
            continue;
        }}
        float cos_n = saturate(dot(projected, v) / projected_length);
        float n_angle = (dot(along, projected) >= 0.0 ? 1.0 : -1.0) * acos_fast(cos_n);
        float lowest_ahead = cos(n_angle + HALF_PI);
        float lowest_behind = cos(n_angle - HALF_PI);
        float horizon_ahead = lowest_ahead;
        float horizon_behind = lowest_behind;
        for (uint index = 0u; index < STEPS; index++) {{
            float s = (float(index) + shift) / float(STEPS);
            float2 offset = round(across * max(s * s * reach, float(index) + 1.0));
            for (uint side = 0u; side < 2u; side++) {{
                float2 at = float2(pixel) + (side == 0u ? offset : -offset);
                if (any(at < 0.0) || any(at >= seen.extent.xy)) continue;
                float there = {NEARNESS_BINDING}.Load(int3(int2(at), 0)).r;
                if (there <= 0.0) continue;
                float3 towards = point_at(at, depth_of(there)) - p;
                float apart = length(towards);
                if (apart < 1e-6) continue;
                float weight = saturate(apart * falloff_multiply + falloff_add);
                float cosine = dot(towards / apart, v);
                if (side == 0u) {{
                    horizon_ahead = max(horizon_ahead, lerp(lowest_ahead, cosine, weight));
                }} else {{
                    horizon_behind = max(horizon_behind, lerp(lowest_behind, cosine, weight));
                }}
            }}
        }}
        float h_behind = n_angle + clamp(-acos_fast(horizon_behind) - n_angle, -HALF_PI, HALF_PI);
        float h_ahead = n_angle + clamp(acos_fast(horizon_ahead) - n_angle, -HALF_PI, HALF_PI);
        float sin_n = sin(n_angle);
        float arc_behind = (cos_n + 2.0 * h_behind * sin_n - cos(2.0 * h_behind - n_angle)) / 4.0;
        float arc_ahead = (cos_n + 2.0 * h_ahead * sin_n - cos(2.0 * h_ahead - n_angle)) / 4.0;
        visible += projected_length * (arc_behind + arc_ahead);
    }}
    return float4(saturate(visible / float(SLICES)), depth, 0.0, 1.0);
}}
"""
)

#: The average over each 4x4 block, of the pixels at about the depth of the one drawn.
OCCLUSION_SMOOTHING_FRAGMENT_SLANG = (
    _OCCLUSION_SHARED_SLANG
    + f"""
[[vk::binding(0, 0)]] Sampler2D {SCANNED_BINDING};

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    float2 here = {SCANNED_BINDING}.Load(int3(pixel, 0)).xy;
    if (here.y <= 0.0) return float4(1.0, 0.0, 0.0, 1.0);
    float sum = 0.0;
    float weights = 0.0;
    int2 size = int2(seen.extent.xy);
    for (int y = -2; y < 2; y++) {{
        for (int x = -2; x < 2; x++) {{
            int2 at = clamp(pixel + int2(x, y), int2(0, 0), size - 1);
            float2 there = {SCANNED_BINDING}.Load(int3(at, 0)).xy;
            float weight = there.y > 0.0 ? saturate(1.0 - abs(there.y - here.y) / (0.03 * here.y)) : 0.0;
            sum += there.x * weight;
            weights += weight;
        }}
    }}
    return float4(weights > 0.0 ? sum / weights : here.x, here.y, 0.0, 1.0);
}}
"""
)

#: The function a project's own ambient occlusion shader holds, which finds how much of the sky the
#: surface drawn at a pixel sees, from 0 for none to 1 for all of it.
OWN_OCCLUSION_FUNCTION = "ambient_occlusion"
OWN_OCCLUSION_SIGNATURE = "float ambient_occlusion(int2 pixel, float depth, float3 position, float3 normal)"

#: What a project's own ambient occlusion shader reads the scene through, written before it.
OWN_OCCLUSION_BEFORE_SLANG = (
    _OCCLUSION_SHARED_SLANG
    + _THE_SCENE_DRAWN_SLANG
    + f"""
// How many pixels wide and high the picture is.
int2 picture_size() {{
    return int2(seen.extent.xy);
}}

// How far ahead the surface drawn at `pixel` lies along the view, in the scene's units; 0 where
// nothing is drawn, and outside the picture.
float depth_at(int2 pixel) {{
    if (any(pixel < 0) || any(pixel >= picture_size())) return 0.0;
    float nearness_there = {NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    return nearness_there > 0.0 ? depth_of(nearness_there) : 0.0;
}}

// Which way the surface drawn at `pixel` faces.
float3 normal_at(int2 pixel) {{
    return normalize({NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
}}

// The way from `position` to the eye.
float3 towards_the_eye(float3 position) {{
    return seen.direction.w > 0.5 ? normalize(seen.origin.xyz - position) : -normalize(seen.direction.xyz);
}}

// How far from a surface the built-in ambient occlusion looks for what hides the sky from it, in
// the scene's units.
float occlusion_radius() {{
    return seen.origin.w;
}}
"""
)

#: The entry point drawing a project's own ambient occlusion shader, written after it.
OWN_OCCLUSION_AFTER_SLANG = f"""
float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    float depth = depth_at(pixel);
    if (depth <= 0.0) return float4(1.0, 0.0, 0.0, 1.0);
    float sky = {OWN_OCCLUSION_FUNCTION}(pixel, depth, point_at(float2(pixel), depth), normal_at(pixel));
    return float4(saturate(sky), depth, 0.0, 1.0);
}}
"""

#: What occludes a surface's sky, as its glossy reflection takes it.
SPECULAR_OCCLUSION_SLANG = """// How much of the dome's light a surface `visible` of the sky reflects towards the eye, seen at
// `n_dot_v` with GGX's `alpha`, the roughness squared: a glossy reflection's lobe mostly passes
// above what occludes the sky around it, so it is dimmed less than the light the surface
// scatters, the less the smoother the surface and the more squarely it is seen (Lagarde and de
// Rousiers, "Moving Frostbite to Physically Based Rendering", 2014), and never more.
float specular_occlusion(float n_dot_v, float visible, float alpha) {
    return max(visible, saturate(pow(saturate(n_dot_v) + visible, exp2(-16.0 * alpha - 1.0)) - 1.0 + visible));
}
"""

#: The surfaces' reading of the occlusion at its pixel, inserted with its binding's number in
#: place of `THE_AMBIENT_OCCLUSION_BINDING_NUMBER`.
AMBIENT_OCCLUSION_READ_SLANG = f"""
[[vk::binding(THE_AMBIENT_OCCLUSION_BINDING_NUMBER, 0)]] Sampler2D {AMBIENT_OCCLUSION_BINDING};

// How much of the dome's light reaches a surface at `position` of the picture, `depth` ahead
// along the view, of `albedo`: all of it where the occlusion was not found for the picture or for
// this surface, as one seen through a see-through surface in front of it. Where the light the
// surfaces around it send was found, it stands for them, and what they fill of the hemisphere is
// hidden, with the occlusion or without.
float ambient_occlusion_reaching(float4 position, float depth, float albedo) {{
    float left_by_the_bounce = bounced_light_reaching(position, depth).a;
    uint width, height;
    {AMBIENT_OCCLUSION_BINDING}.GetDimensions(width, height);
    if (width <= 1u) return left_by_the_bounce;
    float2 found = {AMBIENT_OCCLUSION_BINDING}.Load(int3(int2(position.xy), 0)).xy;
    if (abs(found.y - depth) > 0.02 * depth + 1e-3) return left_by_the_bounce;
    float visible = found.x;
    dome_suns_let_through = visible;
    if (left_by_the_bounce < 1.0) return min(visible, left_by_the_bounce);
    // The light the occluded surfaces around it scatter back, by Jimenez's fit to its color.
    float a = 2.0404 * albedo - 0.3324;
    float b = -4.7951 * albedo + 0.6417;
    float c = 2.7552 * albedo + 0.6903;
    return max(visible, ((visible * a + b) * visible + c) * visible);
}}
"""


class AmbientOcclusion:
    """The occlusion passes' kernels and the targets the frame program holds for them while the
    occlusion is drawn, and the one-texel stand-in a picture without occlusion binds in its
    place."""

    #: The part of the frame the occlusion's targets belong to, which a refusal of them names.
    PART = "ambient occlusion"

    def __init__(self, gpu: Any, project_directory: str) -> None:
        kernel_arguments: "dict[str, Any]" = {
            "color_attachment_formats": [OCCLUSION_FORMAT],
            "vertex_source": FULL_SCREEN_TRIANGLE_SLANG,
            "push_constant_size": struct.calcsize(OCCLUSION_PUSH_CONSTANT_FORMAT),
        }
        self.scan_kernel = gpu.create_graphics_kernel(
            fragment_source=OCCLUSION_SCAN_FRAGMENT_SLANG, label="scene-render-occlusion-scan", **kernel_arguments
        )
        self.smoothing_kernel = gpu.create_graphics_kernel(
            fragment_source=OCCLUSION_SMOOTHING_FRAGMENT_SLANG,
            label="scene-render-occlusion-smoothing",
            **kernel_arguments,
        )
        #: The shader the project names to find the occlusion in place of the scan.
        self.own_shader = OwnShader(
            OwnShaderPart(
                self.PART,
                OWN_OCCLUSION_FUNCTION,
                OWN_OCCLUSION_SIGNATURE,
                OWN_OCCLUSION_BEFORE_SLANG,
                OWN_OCCLUSION_AFTER_SLANG,
                kernel_arguments,
                frozenset({NEARNESS_BINDING, NORMALS_BINDING}),
            ),
            project_directory,
        )
        self.targets = ProgramTargets(OCCLUSION_TARGETS)
        #: The stand-in, held once it is first bound, which every camera of the node binds.
        self.nothing_occluded: "dict[str, Any]" = {}
        self._refused_at: "tuple[int, int] | None" = None

    def passes(
        self, drawn: ProgramTargets, extent: "tuple[int, int]", view: Any, radius: float
    ) -> "list[FramePass]":
        """The scan, or the project's own shader in its place, and the smoothing for a picture `extent` pixels drawn through `view`, from
        the depth and normals pass's targets in `drawn`, each surface's horizon looked for within
        `radius`."""
        constants = PerFrame(occlusion_push_constants(view, extent, radius))
        found_by = self.scan_kernel if self.own_shader.kernel is None else self.own_shader.kernel
        # Only what its shader reads, as the kernel refuses the rest: a project's own may read no
        # normal.
        bindings = {
            name: surface
            for name, surface in {NEARNESS_BINDING: drawn[NEARNESS], NORMALS_BINDING: drawn[NORMALS]}.items()
            if name in found_by.binding_names
        }
        return [
            FramePass(
                "occlusion",
                found_by,
                {
                    "bindings": bindings,
                    "color_targets": [self.targets[OCCLUSION_SCANNED]],
                    "extent": ExtentOf(),
                    "vertex_count": 3,
                    "push_constants": constants,
                },
            ),
            # Timed with the scan, under one name.
            FramePass(
                "occlusion",
                self.smoothing_kernel,
                {
                    "bindings": {SCANNED_BINDING: self.targets[OCCLUSION_SCANNED]},
                    "color_targets": [self.targets[OCCLUSION]],
                    "extent": ExtentOf(),
                    "vertex_count": 3,
                    "push_constants": constants,
                },
            ),
        ]

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold the occlusion's targets at `extent`, for `reason`: warned
        about once for the size, and the picture is drawn without it."""
        if self._refused_at != extent:
            self._refused_at = extent
            log.warning(f"Scene Render draws without ambient occlusion at {extent[0]}x{extent[1]}: {reason}")

    def drawn(self) -> None:
        """A frame was drawn with the occlusion, so a later refusal is warned about again."""
        self._refused_at = None

    def binding(self, gpu: Any, drawn: bool) -> "dict[str, Any]":
        """What the surfaces bind: the occlusion when its passes are `drawn` this frame;
        otherwise the stand-in that leaves the dome's light whole."""
        if drawn:
            return {AMBIENT_OCCLUSION_BINDING: self.targets[OCCLUSION]}
        if not self.nothing_occluded:
            self.nothing_occluded[AMBIENT_OCCLUSION_BINDING] = gpu.acquire_texture(
                1, 1, OCCLUSION_FORMAT, DRAWN_AND_READ_USAGE, stays_in_the_node=True
            )
        return self.nothing_occluded
