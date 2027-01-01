# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The grid a Scene Render's editor view draws on the ground, the plane through the stage's origin
its up axis stands on, with the two axis lines lying in it: objects stand on it and hide it.

Each pixel finds where its ray meets the ground, so the grid has no edge. Its squares are a power
of ten of the stage's units across, and where they would be drawn too small to tell apart they
fade into squares ten times as large.
"""

from __future__ import annotations

import math
import struct
from typing import Any

import numpy

from .scene_render_frame_passes import FramePass
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_targets import COLOR_BLEND, RENDER_TEXTURE_FORMAT

#: The timing the grid reports under.
GROUND_GRID_TIMING = "ground grid"

#: The fewest pixels a square is across before it fades into ones ten times as large.
FEWEST_PIXELS_A_SQUARE = 9.0
#: How far behind where it lies the grid is drawn, as a share of its distance, so a floor lying
#: in the ground's plane hides it whole rather than in torn stripes.
DRAWN_BEHIND = 0.0005
#: The display's encoded colors: the lines', and the X, Y and Z axes', as Studio colors them.
LINE_COLOR = (0.62, 0.62, 0.66)
AXIS_COLORS = ((1.0, 0.42, 0.384), (0.435, 0.827, 0.541), (0.435, 0.608, 1.0))

#: `float4 ground_from_clip[3]; float4 across_line_color; float4 along_line_color; float2 picture;
#: float2 origin; float near; float far; float line_width;`, and a float over: the rows taking a
#: pixel's clip x, y and 1 to where it is on the ground and 1, each over its distance; the colors
#: of the axis lines the ground's two directions run along; and where the stage's origin is from
#: the point the ground is measured from.
GROUND_GRID_PUSH_CONSTANT_FORMAT = "<28f"

GROUND_GRID_FRAGMENT_SLANG = f"""
struct GroundView {{
    float4 ground_from_clip[3];
    float4 across_line_color;
    float4 along_line_color;
    float2 picture;
    float2 origin;
    float near;
    float far;
    float line_width;
    float unused;
}};
[[vk::push_constant]] ConstantBuffer<GroundView> ground;

struct GroundDrawn {{
    float4 color : SV_Target0;
    float depth : SV_Depth;
}};

// How much of a pixel reaching `pixel` on the ground a line `width` pixels wide covers, `off` from
// its middle. A line thinner than the pixel sees it is as faint as the share of it that it covers.
float line_coverage(float off, float pixel, float width) {{
    return saturate(0.5 * (width + 1.0) - off / pixel) * min(width, 1.0);
}}

// How much of the pixel the lines of the squares `square` across cover.
float squares_coverage(float2 at, float2 pixel, float square, float width) {{
    float2 off = abs(frac((at - ground.origin) / square + 0.5) - 0.5) * square;
    // Squares a pixel cannot tell apart cover it evenly.
    float2 told_apart = saturate(square / (pixel * 3.0) - 1.0);
    float across = line_coverage(off.x, pixel.x, width) * told_apart.x;
    float along = line_coverage(off.y, pixel.y, width) * told_apart.y;
    return max(across, along);
}}

// The grid at the pixel at `position`, premultiplied, and the depth it is tested at.
GroundDrawn grid_at(float2 position) {{
    GroundDrawn drawn;
    drawn.color = float4(0.0, 0.0, 0.0, 0.0);
    drawn.depth = 1.0;
    float3 clip = float3(position / ground.picture * 2.0 - 1.0, 1.0);
    float3 over_distance = float3(dot(ground.ground_from_clip[0].xyz, clip),
                                  dot(ground.ground_from_clip[1].xyz, clip),
                                  dot(ground.ground_from_clip[2].xyz, clip));
    // Past the horizon the ray meets the ground behind the eye.
    if (over_distance.z <= 1e-9) return drawn;
    float distance = 1.0 / over_distance.z;
    float2 at = over_distance.xy * distance;
    // How far a pixel to the right and one down reach over the ground.
    float2 right = (float2(ground.ground_from_clip[0].x, ground.ground_from_clip[1].x)
                    - at * ground.ground_from_clip[2].x) * distance * 2.0 / ground.picture.x;
    float2 down = (float2(ground.ground_from_clip[0].y, ground.ground_from_clip[1].y)
                   - at * ground.ground_from_clip[2].y) * distance * 2.0 / ground.picture.y;
    float2 pixel = max(sqrt(right * right + down * down), 1e-12);
    // By the way the pixel reaches least, so squares seen from the side keep their size to the horizon.
    float reach = sqrt(max(length(right) * length(down), 1e-24));
    float size = max(log10(reach * ground.line_width * {FEWEST_PIXELS_A_SQUARE!r}), -6.0);
    float fading = frac(size);
    float square = pow(10.0, ceil(size));
    float covered = 0.40 * (1.0 - fading) * squares_coverage(at, pixel, square, ground.line_width);
    covered = max(covered, lerp(0.70, 0.40, fading) * squares_coverage(at, pixel, square * 10.0, ground.line_width));
    covered = max(covered, 0.70 * squares_coverage(at, pixel, square * 100.0, ground.line_width));
    float4 color = float4({", ".join(map(repr, LINE_COLOR))}, 1.0) * covered;
    // The line along the ground's first direction runs where its second is the origin's.
    float2 off = abs(at - ground.origin);
    float across = line_coverage(off.y, pixel.y, 1.5 * ground.line_width);
    float along = line_coverage(off.x, pixel.x, 1.5 * ground.line_width);
    color = lerp(color, float4(ground.across_line_color.rgb, 1.0), 0.9 * across);
    color = lerp(color, float4(ground.along_line_color.rgb, 1.0), 0.9 * along);
    // Seen along the ground, where its lines close up, it fades.
    float closing = saturate(min(length(right), length(down)) / max(length(right), length(down)) * 40.0);
    drawn.color = color * closing;
    float behind = clamp(distance * {1.0 + DRAWN_BEHIND!r}, ground.near, ground.far);
    // Short of the far side, which the picture's background is at: past the scene it still shows.
    drawn.depth = min(ground.far * (behind - ground.near) / ((ground.far - ground.near) * behind), 0.9999999);
    return drawn;
}}

GroundDrawn main(float4 position : SV_Position) {{
    GroundDrawn drawn = grid_at(position.xy);
    if (drawn.color.a <= 0.0) discard;
    return drawn;
}}
"""


def ground_grid_push_constants(view: Any, extent: "tuple[int, int]", z_up: bool, line_width: float) -> "bytes | None":
    """The block the grid reads for a picture of `extent` drawn through the perspective `view` of a
    stage whose ground is the plane its up axis stands on, its lines `line_width` pixels wide;
    `None` for an eye in that plane, which sees none of it."""
    clip_columns, eye, _, near, far, _ = view
    rows = numpy.array(clip_columns, dtype=numpy.float64).reshape(4, 4)
    first, second, up = (0, 1, 2) if z_up else (0, 2, 1)
    height = abs(eye[up])
    if height <= near * 1e-6:
        return None
    # Measured from a line of the largest squares near the eye, where a float is finest.
    step = 10.0 ** (math.ceil(math.log10(height)) + 4)
    from_point = numpy.zeros(3)
    from_point[first], from_point[second] = (round(eye[axis] / step) * step for axis in (first, second))
    clip_from_ground = numpy.stack(
        [rows[[0, 1, 3], first], rows[[0, 1, 3], second], rows[[0, 1, 3], :3] @ from_point + rows[[0, 1, 3], 3]], axis=1
    )
    try:
        ground_from_clip = numpy.linalg.inv(clip_from_ground)
    except numpy.linalg.LinAlgError:
        return None
    padded = numpy.zeros((3, 4))
    padded[:, :3] = ground_from_clip
    return struct.pack(
        GROUND_GRID_PUSH_CONSTANT_FORMAT,
        *padded.ravel(),
        *AXIS_COLORS[first], 1.0,
        *AXIS_COLORS[second], 1.0,
        *extent,
        -from_point[first], -from_point[second],
        near, far, line_width, 0.0,
    )  # fmt: skip


class GroundGrid:
    """The grid on the ground of a Scene Render's editor view."""

    def __init__(self, gpu: Any) -> None:
        self._kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[RENDER_TEXTURE_FORMAT],
            color_blend=COLOR_BLEND,
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=GROUND_GRID_FRAGMENT_SLANG,
            push_constant_size=struct.calcsize(GROUND_GRID_PUSH_CONSTANT_FORMAT),
            depth_test="less",
            depth_write=False,
            label="scene-render-ground-grid",
        )

    def passes(
        self, view: Any, extent: "tuple[int, int]", z_up: bool, line_width: float, picture: Any, depth: Any
    ) -> "list[FramePass]":
        """The pass laying the grid over the editor's `picture`, whose scene drew `depth`."""
        constants = ground_grid_push_constants(view, extent, z_up, line_width)
        if constants is None:
            return []
        return [
            FramePass(
                GROUND_GRID_TIMING,
                self._kernel,
                {
                    "bindings": {},
                    "vertex_count": 3,
                    "extent": extent,
                    "push_constants": constants,
                    "color_targets": [picture],
                    "depth_target": depth,
                    "keep": [picture, depth],
                },
            )
        ]
