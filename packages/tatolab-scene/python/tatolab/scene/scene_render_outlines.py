# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The outlines a Scene Render's editor view draws where the scene's lights and cameras are, which
have no surface of their own to see or to click: a shape for a light's kind, with a line the way it
shines, and for a camera the edges of what it sees, with a mark over its picture's top, filled for
the one the node's own picture looks through.

Each is the same size in the view however far it is, and is tested against the scene's depth, so an
object in front hides it. A pick finds the one whose line it lands beside.
"""

from __future__ import annotations

import math
import struct
from collections.abc import Sequence
from typing import Any

import numpy

from .scene_render_frame_passes import FramePass
from .scene_render_frame_program import Counts, PerFrame
from .scene_render_targets import COLOR_BLEND, PICK_TEXTURE_FORMAT, RENDER_TEXTURE_FORMAT

#: The timing the outlines report under.
OUTLINES_TIMING = "outlines"

#: How many pixels of the view one unit of a light's shape is long.
LIGHT_SHAPE_PIXELS = 24.0
_CIRCLE_LINES = 24
#: How far a camera's picture is drawn from its middle, along the longer way, in pixels of the
#: view; the farthest it is drawn from the camera, as one seeing little would have it far off; and
#: how far from an orthographic camera, which has no point it sees from.
CAMERA_PICTURE_PIXELS = 34.0
FARTHEST_CAMERA_PICTURE_PIXELS = 110.0
ORTHOGRAPHIC_CAMERA_PICTURE_PIXELS = 60.0

#: How wide, in points of the screen, a line and the dark edge around it are, those of the prim
#: selected, and the band along a line a pick lands on.
LINE_WIDTH, EDGE_WIDTH = 1.5, 4.0
SELECTED_LINE_WIDTH, SELECTED_EDGE_WIDTH = 2.0, 5.0
PICKED_WIDTH = 10.0

OUTLINES_DESCRIPTION = (
    "Outline each light and camera in the editor view, hidden by the objects in front of it, and pick it "
    "by its lines."
)

#: Each row, of a line or of a filled triangle: where the light or camera stands and the line's
#: width in points, 0 for a triangle; then three corners from there in pixels of the view, a line
#: having two, with the color's index, the number a pick answers and a float over.
FLOATS_PER_ROW = 16
OUTLINE_INPUT = {
    "stride": 4 * FLOATS_PER_ROW,
    "attributes": [{"location": at, "format": "rgba32_float", "offset": 16 * at} for at in range(4)],
    "input_rate": "instance",
}
_EDGE, _LINE, _SELECTED_LINE = range(3)
#: The display's encoded colors by that index, premultiplied, as Studio colors them.
_COLORS = ((0.0467, 0.0467, 0.0522, 0.7), (0.941, 0.941, 0.949, 1.0), (0.165, 0.357, 1.0, 1.0))

#: `float4 clip_columns[4]; float near; float far; float2 picture; float pixels_per_point;
#: float picking;`, and two floats over.
OUTLINE_PUSH_CONSTANT_FORMAT = "<24f"
_CORNERS_OF_A_LINE = 6

_SHARED_SLANG = """
struct OutlineView {
    float4 clip_columns[4];
    float near;
    float far;
    float2 picture;
    float pixels_per_point;
    float picking;
    float2 unused;
};
[[vk::push_constant]] ConstantBuffer<OutlineView> view;

struct Seen {
    float4 position : SV_Position;
    // The line's ends in pixels of the view, and half its width; below 0 for a filled triangle.
    nointerpolation float4 ends : TEXCOORD0;
    nointerpolation float half_width : TEXCOORD1;
    nointerpolation float2 color_and_number : TEXCOORD2;
};
"""

OUTLINE_VERTEX_SLANG = f"""
{_SHARED_SLANG}

struct Row {{
    [[vk::location(0)]] float4 at_and_width : OUTLINE_AT;
    [[vk::location(1)]] float4 first_and_color : OUTLINE_FIRST;
    [[vk::location(2)]] float4 second_and_number : OUTLINE_SECOND;
    [[vk::location(3)]] float4 third : OUTLINE_THIRD;
}};

// Where `at` is in clip space: x, y and how far along the view it is.
float3 clip_of(float3 at) {{
    float4 point = float4(at, 1.0);
    return float3(dot(point, view.clip_columns[0]), dot(point, view.clip_columns[1]), dot(point, view.clip_columns[3]));
}}

// The depth of what is `along` the view. The near and far sides are fitted to the meshes, and a light
// or camera is drawn before the one as before every mesh, and past the other as over the background.
float depth_at(float along) {{
    return clamp(view.near * (view.far - along) / ((view.far - view.near) * along), 1e-30, 1.0);
}}

bool is_behind_the_eye(float3 clip) {{
    return clip.z <= view.far * 1e-6;
}}

float2 pixel_of(float3 clip) {{
    return (clip.xy / clip.z * 0.5 + 0.5) * view.picture;
}}

Seen main(Row row, uint corner : SV_VulkanVertexID) {{
    Seen seen;
    // Past the near side of the clip space, where nothing is drawn.
    seen.position = float4(0.0, 0.0, -1.0, 1.0);
    seen.ends = float4(0.0, 0.0, 0.0, 0.0);
    seen.half_width = -1.0;
    seen.color_and_number = float2(row.first_and_color.w, row.second_and_number.w);
    float3 middle = clip_of(row.at_and_width.xyz);
    if (is_behind_the_eye(middle)) return seen;
    // How long a pixel of the view is in the scene where the light or the camera stands.
    float pixel = 2.0 * middle.z / (length(view.clip_columns[1].xyz) * view.picture.y);
    float3 first = clip_of(row.at_and_width.xyz + row.first_and_color.xyz * pixel);
    float3 second = clip_of(row.at_and_width.xyz + row.second_and_number.xyz * pixel);
    if (is_behind_the_eye(first) || is_behind_the_eye(second)) return seen;
    float width = row.at_and_width.w;
    if (width <= 0.0) {{
        float3 third = clip_of(row.at_and_width.xyz + row.third.xyz * pixel);
        if (is_behind_the_eye(third)) return seen;
        float3 clip = corner == 0u ? first : corner == 1u ? second : third;
        seen.position = float4(clip.xy, depth_at(clip.z) * clip.z, clip.z);
        return seen;
    }}
    seen.half_width = 0.5 * (view.picking > 0.0 ? {PICKED_WIDTH!r} : width) * view.pixels_per_point;
    float2 from = pixel_of(first);
    float2 to = pixel_of(second);
    seen.ends = float4(from, to);
    float2 way = to - from;
    way = dot(way, way) > 1e-8 ? normalize(way) : float2(1.0, 0.0);
    // The line with its round ends, and a pixel past it for its soft edge.
    float reach = seen.half_width + 1.0;
    bool at_the_end = corner == 1u || corner == 2u || corner == 4u;
    float side = corner == 2u || corner == 4u || corner == 5u ? 1.0 : -1.0;
    float2 at = (at_the_end ? to + way * reach : from - way * reach) + float2(-way.y, way.x) * side * reach;
    float along = at_the_end ? second.z : first.z;
    seen.position = float4((at / view.picture * 2.0 - 1.0) * along, depth_at(along) * along, along);
    return seen;
}}
"""

OUTLINE_COVERAGE_SLANG = """
// How much of the pixel at `position` the line or triangle covers.
float outline_coverage(float2 position, float4 ends, float half_width) {
    if (half_width < 0.0) return 1.0;
    float2 along = ends.zw - ends.xy;
    float2 from = position - ends.xy;
    float share = saturate(dot(from, along) / max(dot(along, along), 1e-8));
    return saturate(half_width + 0.5 - length(from - along * share));
}
"""

OUTLINE_FRAGMENT_SLANG = f"""
{_SHARED_SLANG}
{OUTLINE_COVERAGE_SLANG}
static const float4 COLORS[{len(_COLORS)}] = {{
    {", ".join(f"float4({', '.join(map(repr, color))})" for color in _COLORS)}
}};

float4 main(Seen seen) : SV_Target0 {{
    float covered = outline_coverage(seen.position.xy, seen.ends, seen.half_width);
    if (covered <= 0.0) discard;
    return COLORS[int(seen.color_and_number.x)] * covered;
}}
"""

OUTLINE_PICK_FRAGMENT_SLANG = f"""
{_SHARED_SLANG}
{OUTLINE_COVERAGE_SLANG}
// Below 0, where a mesh's number is above it: less the light's or camera's number, which is from 1.
float4 main(Seen seen) : SV_Target0 {{
    if (outline_coverage(seen.position.xy, seen.ends, seen.half_width) < 0.5) discard;
    return float4(-seen.color_and_number.y, 0.0, 0.0, 0.0);
}}
"""


def _line(*points: "Sequence[float] | numpy.ndarray") -> "numpy.ndarray":
    return numpy.array(points, dtype=numpy.float64)


def _circle(radius: float, z: float = 0.0, turns: float = 1.0) -> "numpy.ndarray":
    """A circle about the light's own Z at `z`, or its first `turns` of one."""
    angles = numpy.linspace(0.0, 2.0 * math.pi * turns, _CIRCLE_LINES + 1)
    return numpy.stack([numpy.cos(angles) * radius, numpy.sin(angles) * radius, numpy.full_like(angles, z)], axis=1)


def _arrow(start: float, end: float) -> "list[numpy.ndarray]":
    """A line the way the light shines, along its own -Z, with a head on it."""
    return [
        _line((0, 0, -start), (0, 0, -end)),
        _line((-0.35, 0, -end + 0.6), (0, 0, -end), (0.35, 0, -end + 0.6)),
        _line((0, -0.35, -end + 0.6), (0, 0, -end), (0, 0.35, -end + 0.6)),
    ]


_AROUND = tuple(numpy.array(way, dtype=numpy.float64) for way in ((1, 0, 0), (0, 1, 0), (-1, 0, 0), (0, -1, 0)))
_ALONG_Z = numpy.array((0.0, 0.0, 1.0))

#: Each kind's lines in the light's own axes: one that shines every way, a sphere or a dome, has no
#: line for a direction.
LIGHT_SHAPES: "dict[str, list[numpy.ndarray]]" = {
    "distant": [_circle(0.6), *(_line(way * 0.6, way * 0.6 - _ALONG_Z * 1.6) for way in _AROUND), *_arrow(0.0, 3.2)],
    "sphere": [
        _circle(0.6),
        _circle(0.6)[:, [0, 2, 1]],
        _circle(0.6)[:, [2, 0, 1]],
        *(_line(way * 0.95, way * 1.4) for way in (*_AROUND, _ALONG_Z, -_ALONG_Z)),
    ],
    "spot": [_circle(0.9, -1.8), *(_line((0, 0, 0), way * 0.9 - _ALONG_Z * 1.8) for way in _AROUND), *_arrow(0.0, 3.2)],
    "rect": [_line((-1, -0.7, 0), (1, -0.7, 0), (1, 0.7, 0), (-1, 0.7, 0), (-1, -0.7, 0)), *_arrow(0.0, 2.4)],
    "disk": [_circle(0.9), *_arrow(0.0, 2.4)],
    "dome": [_circle(1.1)[:, [0, 2, 1]], _circle(1.1, turns=0.5), _circle(1.1, turns=0.5)[:, [2, 1, 0]]],
}


def _ends(shape: "Sequence[numpy.ndarray]") -> "tuple[numpy.ndarray, numpy.ndarray]":
    """Where each line of `shape` starts and where it ends, a row each."""
    return numpy.concatenate([line[:-1] for line in shape]), numpy.concatenate([line[1:] for line in shape])


#: Each kind's lines as `_ends` gives them, in pixels of the view: a scene's lights can move each frame.
_LIGHT_ENDS = {kind: _ends([line * LIGHT_SHAPE_PIXELS for line in shape]) for kind, shape in LIGHT_SHAPES.items()}


def camera_lines(half_width: float, half_height: float, orthographic: bool) -> "tuple[list[numpy.ndarray], numpy.ndarray]":
    """The lines of a camera seeing `half_width` and `half_height` to each side, in its own axes and
    pixels of the view: the edges of its picture, the lines out to them and the mark over its top;
    then that mark's three corners."""
    longer = max(half_width, half_height)
    away = (
        ORTHOGRAPHIC_CAMERA_PICTURE_PIXELS
        if orthographic
        else min(CAMERA_PICTURE_PIXELS / longer, FARTHEST_CAMERA_PICTURE_PIXELS)
    )
    edge = CAMERA_PICTURE_PIXELS / longer if orthographic else away
    across, up = half_width * edge, half_height * edge
    corners = _line((-across, up, -away), (across, up, -away), (across, -up, -away), (-across, -up, -away))
    behind = corners * (1.0, 1.0, 0.0) if orthographic else numpy.zeros((4, 3))
    mark = _line(
        (-across * 0.5, up * 1.15, -away), (across * 0.5, up * 1.15, -away), (0.0, up * 1.15 + across * 0.5, -away)
    )
    closed = [corners, mark, *([behind] if orthographic else [])]
    return [
        *(numpy.stack(ends) for ends in zip(behind, corners)),
        *(numpy.concatenate([points, points[:1]]) for points in closed),
    ], mark


def _directions(axes: "Sequence[Sequence[float]]") -> "numpy.ndarray":
    """The directions of `axes`, a row each, the stage's own in place of one scaled to nothing."""
    rows = numpy.array(axes, dtype=numpy.float64)
    lengths = numpy.linalg.norm(rows, axis=1, keepdims=True)
    return numpy.where(lengths > 0.0, rows / numpy.where(lengths > 0.0, lengths, 1.0), numpy.eye(3))


def outline_rows(
    lights: "Sequence[dict[str, Any]]", cameras: "Sequence[dict[str, Any]]", selected: "str | None"
) -> "numpy.ndarray":
    """The rows of the outlines of `lights` and `cameras`, each as the editor view reports it, the one
    at `selected` marked: every line's dark edge, then every line over them all, then each filled mark."""
    edges: "list[numpy.ndarray]" = []
    lines: "list[numpy.ndarray]" = []
    marks: "list[numpy.ndarray]" = []
    for number, seen in enumerate([*lights, *cameras], start=1):
        filled = None
        if "sees" in seen:
            half_width, half_height = seen["sees"]
            shape, mark = camera_lines(half_width, half_height, seen["orthographic"])
            starts, ends = _ends(shape)
            filled = mark if seen["looked_through"] else None
        else:
            starts, ends = _LIGHT_ENDS[seen["kind"]]
        directions = _directions(seen["axes"])
        rows = numpy.zeros((len(starts), FLOATS_PER_ROW), dtype="<f4")
        rows[:, 0:3] = seen["pivot"]
        rows[:, 4:7] = starts @ directions
        rows[:, 8:11] = ends @ directions
        rows[:, 11] = number
        is_selected = seen["path"] == selected
        color = _SELECTED_LINE if is_selected else _LINE
        edge = rows.copy()
        edge[:, 3], edge[:, 7] = SELECTED_EDGE_WIDTH if is_selected else EDGE_WIDTH, _EDGE
        rows[:, 3], rows[:, 7] = SELECTED_LINE_WIDTH if is_selected else LINE_WIDTH, color
        edges.append(edge)
        lines.append(rows)
        if filled is not None:
            corners = filled @ directions
            row = numpy.zeros((1, FLOATS_PER_ROW), dtype="<f4")
            row[0, 0:3], row[0, 4:7], row[0, 8:11], row[0, 12:15] = seen["pivot"], *corners
            row[0, 7], row[0, 11] = color, number
            marks.append(row)
    return numpy.concatenate([*edges, *lines, *marks]) if lines else numpy.zeros((0, FLOATS_PER_ROW), dtype="<f4")


def outline_push_constants(view: Any, extent: "tuple[int, int]", pixels_per_point: float, picking: bool) -> bytes:
    """The block the outlines read for a picture of `extent` drawn through the perspective `view`."""
    clip_columns, _, _, near, far, _ = view
    return struct.pack(
        OUTLINE_PUSH_CONSTANT_FORMAT, *clip_columns, near, far, *extent, pixels_per_point, float(picking), 0.0, 0.0
    )


class SceneOutlines:
    """The outlines of the lights and cameras in a Scene Render's editor view."""

    def __init__(self, gpu: Any) -> None:
        def kernel(label: str, format_drawn: str, fragment: str, **blend: Any) -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=[format_drawn],
                vertex_source=OUTLINE_VERTEX_SLANG,
                fragment_source=fragment,
                vertex_input=[OUTLINE_INPUT],
                push_constant_size=struct.calcsize(OUTLINE_PUSH_CONSTANT_FORMAT),
                depth_test="greater",
                depth_write=False,
                cull_mode="none",
                label=label,
                **blend,
            )

        self._drawn = kernel("scene-render-outlines", RENDER_TEXTURE_FORMAT, OUTLINE_FRAGMENT_SLANG, color_blend=COLOR_BLEND)
        self._picked = kernel("scene-render-outlines-pick", PICK_TEXTURE_FORMAT, OUTLINE_PICK_FRAGMENT_SLANG)
        self._paths: "list[str]" = []
        self._taken: Any = None
        self._buffer: Any = None
        self._count = 0

    def take_up(
        self,
        gpu: Any,
        lights: "Sequence[dict[str, Any]]",
        cameras: "Sequence[dict[str, Any]]",
        selected: "str | None",
        looked_through: "str | None",
    ) -> None:
        """Outline `lights` and `cameras`, as the editor view reports them, from now on, the one at
        `selected` marked, and not the camera at `looked_through`, which the view looks through."""
        cameras = [camera for camera in cameras if camera["path"] != looked_through]
        taken = ([*lights], cameras, selected)
        if taken == self._taken:
            return
        self._taken = None
        rows = outline_rows(lights, cameras, selected)
        data = rows.tobytes()
        if data:
            if self._buffer is None or self._buffer.byte_size < len(data):
                # The engine frees the one let go of once no draw reads it.
                self._buffer = gpu.create_geometry_buffer(data, ["vertex"], 2 * len(data))
            else:
                self._buffer.write(data)
        self._count, self._paths = len(rows), [seen["path"] for seen in (*lights, *cameras)]
        self._taken = taken

    def clear(self) -> None:
        """Outline nothing from now on."""
        self._taken, self._count, self._paths = None, 0, []

    def _passes(
        self, kernel: Any, view: Any, extent: "tuple[int, int]", pixels_per_point: float, target: Any, depth: Any,
        render_area: Any,
    ) -> "list[FramePass]":
        if not self._count:
            return []
        return [
            FramePass(
                OUTLINES_TIMING,
                kernel,
                {
                    "bindings": {},
                    "vertex_buffers": [self._buffer],
                    "vertex_count": _CORNERS_OF_A_LINE,
                    "draw_counts": Counts({"instance_count": self._count, "first_instance": 0}),
                    "extent": render_area,
                    "push_constants": PerFrame(outline_push_constants(view, extent, pixels_per_point, kernel is self._picked)),
                    "color_targets": [target],
                    "depth_target": depth,
                    "keep": [target, depth],
                },
            )
        ]

    def passes(
        self, view: Any, extent: "tuple[int, int]", pixels_per_point: float, picture: Any, depth: Any, render_area: Any
    ) -> "list[FramePass]":
        """The pass laying the outlines over the editor's `picture` of `extent`, each frame's `render_area`,
        whose scene drew `depth`."""
        return self._passes(self._drawn, view, extent, pixels_per_point, picture, depth, render_area)

    def pick_passes(self, view: Any, extent: "tuple[int, int]", pixels_per_point: float, picked: Any, depth: Any) -> "list[FramePass]":
        """The pass drawing the number of each outline over `picked`, which holds the meshes'."""
        return self._passes(self._picked, view, extent, pixels_per_point, picked, depth, extent)

    def path_numbered(self, number: int) -> str:
        """The path of the light or camera the pick pass draws as `number`."""
        return self._paths[number - 1]
