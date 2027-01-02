# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How far each pixel of Scene Render's picture moved since the frame before, in pixels.

The depth and normals pass draws each corner twice: where it is, and where the frame before had
it, by the frame before's records (each mesh's place, its skeleton's pose, its blend shapes'
weights), each instanced copy's row, and the camera. What it leaves is the motion of every
surface drawn. A pass after it adds the motion of what no surface covers, which moves with the
camera alone, as far away as the camera sees. The anti-aliasing finds the frames before by this
picture, and the node hands it on as `motion`, as Optical flow hands on its own: red to the right,
green down.

A frame with none before it to measure from moves nothing: the first one, one of another size, one
of a scene or a camera taken up anew, and one after a cut, where the camera is somewhere else than
it could have moved to in a frame.
"""

from __future__ import annotations

import math
import struct
from dataclasses import dataclass
from typing import Any, Sequence

import numpy

from tatolab.sdk import NodeOutputTextureRing

from .scene_render_frame_passes import (
    NEARNESS,
    SURFACE_MOTION,
    FramePass,
    ProgramTargets,
)
from .scene_render_frame_program import ExtentOf, PerFrame, ProgramExport, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_material_pictures import MOST_MATERIAL_PICTURES
from .scene_render_occlusion import rays_of
from .scene_render_color_pass_bindings import CLAMPED_IMAGES_BINDING_NUMBER
from .scene_render_shaders import SCENE_RENDER_DEPTH_FRAGMENT_SLANG, SCENE_RENDER_VERTEX_SLANG
from .scene_render_targets import DRAWN_AND_SAMPLED_USAGE
from .scene_render_instances import WHERE_THE_FRAME_BEFORE_HAD_EACH_COPY

#: The motion's format: across in red and down in green, as Optical flow hands its own on.
MOTION_FORMAT = "rg16_float"
MOTION_DESCRIPTION = (
    "How far each pixel moved since the last frame, in pixels, red to the right and green "
    "down, as an Optical flow node hands it on: what moved in the scene and the camera's "
    "own motion, 0 right after a cut. Link it to a node that blurs or follows what moves"
)
#: The format the depth and normals pass leaves the surfaces' motion in: that, then in blue 1 where the
#: surface is drawn with a material a live picture of which changed this frame, and 0 elsewhere, and in
#: alpha one over the distance the surface drawn was at in the frame before, 0 where that had it behind the camera.
SURFACE_MOTION_FORMAT = "rgba16_float"

#: The motion, in both directions, of what the frame before had behind the camera, which was
#: nowhere in its picture: the smallest a half float holds in full, too small to move anything, and
#: apart from the exact 0 of what did not move, so the anti-aliasing takes no frame before for it.
NOWHERE_IN_THE_FRAME_BEFORE = "6.103515625e-5"

#: The most the camera turns in a frame, in degrees, and the most it moves, as a share of the
#: length across the scene: past either it was cut to where it is.
MOST_DEGREES_TURNED_IN_A_FRAME = 30.0
MOST_OF_THE_SCENE_MOVED_IN_A_FRAME = 0.25
#: A camera on its way that moves this many times as far as in the frame before, and past this share of
#: the length across the scene, was cut to where it is, as one is whose path begins again elsewhere.
MOST_TIMES_THE_MOVE_BEFORE = 20.0
MOST_OF_THE_SCENE_LEAPT_IN_A_FRAME = 0.02

#: The bindings the depth and normals pass reads the frame before through.
RECORDS_BEFORE_BINDING = "records_before"
FRAME_BEFORE_BINDING = "frame_before"

#: `float4 clip_column[4]; float4 settings;`: the frame before's clip columns, then whether the
#: records changed since, the picture's width and height, and whether there is a frame before; then
#: `float4 before_depths;`: the near and far depths the frame before was seen between; then
#: `int4 shows_anew_0, shows_anew_1;`: the materials a live picture of which changed this frame,
#: by their index in the drawing, -1 past the last.
FRAME_BEFORE_FORMAT = f"<24f{MOST_MATERIAL_PICTURES}i"
#: `float4 at, at_x, at_y, along, along_x, along_y, settings;`: where the point drawn at a pixel
#: lands in the frame before's clip space, `at + depth * along`, each affine in the pixel's place on
#: the picture from -1 to 1; then the far depth and whether there is a frame before.
CAMERA_MOTION_PUSH_CONSTANT_FORMAT = "<28f"

_FRAME_BEFORE_SLANG = f"""
[[vk::binding({CLAMPED_IMAGES_BINDING_NUMBER + 1}, 0)]] cbuffer {FRAME_BEFORE_BINDING} {{
    float4 before_clip_column_0;
    float4 before_clip_column_1;
    float4 before_clip_column_2;
    float4 before_clip_column_3;
    float4 before_settings;
    float4 before_depths;
    int4 shows_anew_0;
    int4 shows_anew_1;
}};
"""


def _replaced(source: str, *replacements: "tuple[str, str]") -> str:
    """`source` with each text, which it holds once, replaced."""
    for text, by in replacements:
        assert source.count(text) == 1, text
        source = source.replace(text, by)
    return source


#: What the vertex stage hands the fragment beside the rest: the corner's clip position now and in
#: the frame before, both without the anti-aliasing's jitter.
_CLIP_POSITIONS_HANDED_ON = (
    "    float2 displaced : DISPLACED;\n};",
    """    float2 displaced : DISPLACED;
    float4 clip_now : CLIP_NOW;
    float4 clip_before : CLIP_BEFORE;
};""" + _FRAME_BEFORE_SLANG,
)

#: The depth and normals pass's vertex stage: every pass's, with where the frame before had each
#: corner beside where it is.
SCENE_RENDER_DEPTH_AND_MOTION_VERTEX_SLANG = _replaced(
    SCENE_RENDER_VERTEX_SLANG,
    _CLIP_POSITIONS_HANDED_ON,
    (
        "    [[vk::location(9)]] float4 copy_color : COPY_COLOR;\n};",
        f"""    [[vk::location(9)]] float4 copy_color : COPY_COLOR;
    // Where the frame before had the copy, and its size there.
    [[vk::location(10)]] float4 copy_at_before : COPY_AT_BEFORE;
    [[vk::location(11)]] float4 copy_size_before : COPY_SIZE_BEFORE;
}};

[[vk::binding({CLAMPED_IMAGES_BINDING_NUMBER + 2}, 0)]] Sampler2D {RECORDS_BEFORE_BINDING};""",
    ),
    (
        "    output.copy = 0.0;\n",
        """    output.copy = 0.0;
    output.clip_now = float4(0.0, 0.0, 0.0, 1.0);
    output.clip_before = float4(0.0, 0.0, 0.0, 1.0);
""",
    ),
    (
        """                           : view.near * (view.far - output.camera_depth) / (view.far - view.near);
    return output;
}""",
        f"""                           : view.near * (view.far - output.camera_depth) / (view.far - view.near);
    output.clip_now = output.clip_position;
    output.clip_before = output.clip_position;
    if (before_settings.w > 0.5) {{
        float3 placed_before = placed, moved_before = moved;
        if (before_settings.x > 0.5) {{
            // A card's corner keeps its place in the card, whose video says how wide it is.
            float3 position_before = position;
            if (drawn_as.z == 0.0) {{
                position_before = corner.position_and_mesh.xyz;
                float3 turned = corner.normal, front_turned = turned, tangent_turned = turned, bitangent_turned = turned;
                apply_the_blend_shapes({RECORDS_BEFORE_BINDING}, record, point, position_before, turned);
                apply_the_skin({RECORDS_BEFORE_BINDING}, record, point, position_before, turned, front_turned,
                               tangent_turned, bitangent_turned);
            }}
            placed_before = placed_by({RECORDS_BEFORE_BINDING}, record, position_before);
            float height_before;
            moved_before = moved_by_its_heights({RECORDS_BEFORE_BINDING}, record, int(drawn_as.x), point,
                                                corner.texture_coordinates, corner.copy_size_before.xyz,
                                                height_before);
        }} else if (any(corner.copy_size_before.xyz != copy_size)) {{
            // The way heights stand on a copy goes by its size.
            float height_before;
            moved_before = moved_by_its_heights(records, record, int(drawn_as.x), point, corner.texture_coordinates,
                                                corner.copy_size_before.xyz, height_before);
        }}
        float4 at_before = float4(placed_before * corner.copy_size_before.xyz + corner.copy_at_before.xyz
                                  + moved_before, 1.0);
        output.clip_before = float4(dot(at_before, before_clip_column_0), dot(at_before, before_clip_column_1),
                                    dot(at_before, before_clip_column_2), dot(at_before, before_clip_column_3));
    }}
    return output;
}}""",
    ),
)

#: One over the distance a point was at in the frame before, which had it at `clip` and was seen between
#: the near and far depths `depths`: 0 for a point behind the camera.
ONE_OVER_THE_DISTANCE_BEFORE_SLANG = """
float one_over_the_distance_before(float4 clip, bool orthographic, float2 depths) {
    float distance = orthographic ? lerp(depths.x, depths.y, clip.z) : clip.w;
    return distance > 1e-6 ? 1.0 / distance : 0.0;
}
"""

#: The depth and normals pass's fragment stage, with how far the surface moved across the picture.
SCENE_RENDER_DEPTH_AND_MOTION_FRAGMENT_SLANG = _replaced(
    SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
    (_CLIP_POSITIONS_HANDED_ON[0], _CLIP_POSITIONS_HANDED_ON[1] + ONE_OVER_THE_DISTANCE_BEFORE_SLANG),
    (
        "    float4 normal : SV_Target1;\n};",
        """    float4 normal : SV_Target1;
    float4 motion : SV_Target2;
};""",
    ),
    (
        "    result.normal = float4(n, reflected_roughness(fragment, n));\n",
        f"""    result.normal = float4(n, reflected_roughness(fragment, n));
    // Both are taken alike, so what did not move is exactly 0.
    result.motion.xy = fragment.clip_before.w > 1e-6
        ? (fragment.clip_now.xy / fragment.clip_now.w - fragment.clip_before.xy / fragment.clip_before.w)
            * 0.5 * before_settings.yz
        : float2({NOWHERE_IN_THE_FRAME_BEFORE}, {NOWHERE_IN_THE_FRAME_BEFORE});
    result.motion.w = one_over_the_distance_before(fragment.clip_before, (view.flags & FLAG_ORTHOGRAPHIC) != 0u,
                                                   before_depths.xy);
    // Which of the materials it is, counted from 1, so the edge between two such surfaces is told
    // from the inside of one.
    result.motion.z = 0.0;
    if (fragment.card == 0 && fragment.material >= 0) {{
        for (int place = 0; place < 4; place++) {{
            if (shows_anew_0[place] == fragment.material) result.motion.z = float(place) + 1.0;
            if (shows_anew_1[place] == fragment.material) result.motion.z = float(place) + 5.0;
        }}
    }}
""",
    ),
)

#: The motion of the whole picture: of the surface drawn at a pixel, and where none is, of what
#: is as far away as the camera sees.
WHOLE_MOTION_FRAGMENT_SLANG = f"""
static const float NOWHERE_IN_THE_FRAME_BEFORE = {NOWHERE_IN_THE_FRAME_BEFORE};
""" + """
struct CameraMotion {
    float4 at;
    float4 at_x;
    float4 at_y;
    float4 along;
    float4 along_x;
    float4 along_y;
    float4 settings;
};
[[vk::push_constant]] ConstantBuffer<CameraMotion> before;

[[vk::binding(0, 0)]] Sampler2D nearness;
[[vk::binding(1, 0)]] Sampler2D surface_motion;

float2 main(float4 position : SV_Position) : SV_Target0 {
    int2 pixel = int2(position.xy);
    if (nearness.Load(int3(pixel, 0)).r > 0.0) return surface_motion.Load(int3(pixel, 0)).xy;
    if (before.settings.y <= 0.0) return float2(0.0, 0.0);
    uint width, height;
    nearness.GetDimensions(width, height);
    float2 size = float2(float(width), float(height));
    float2 place = (float2(pixel) + 0.5) / size * 2.0 - 1.0;
    float4 landed = before.at + place.x * before.at_x + place.y * before.at_y
        + before.settings.x * (before.along + place.x * before.along_x + place.y * before.along_y);
    if (landed.w <= 1e-6) return float2(NOWHERE_IN_THE_FRAME_BEFORE, NOWHERE_IN_THE_FRAME_BEFORE);
    return (place - landed.xy / landed.w) * 0.5 * size;
}
"""


@dataclass(frozen=True)
class FrameMeasured:
    """What a frame's motion is measured by: its view, as `DrawingTextures.view` hands it back,
    its picture's size, what it draws and through which camera, and the time code its camera is
    played at, if it is played."""

    view: Any
    extent: "tuple[int, int]"
    scene_and_camera: Any
    time_code: "float | None" = None


def axes_of(view: Any) -> "numpy.ndarray":
    """The directions `view`'s camera has to its right, above it and ahead of it, each of length 1."""
    origins, directions = rays_of(view)
    # What moves across the picture is where an orthographic view's rays start, and where a
    # perspective one's point.
    across = origins[1:] if view[5] else directions[1:]
    axes = numpy.array([*across, view[2]], numpy.float64)
    return axes / numpy.maximum(numpy.linalg.norm(axes, axis=1, keepdims=True), 1e-12)


def moved_between(before: FrameMeasured, now: FrameMeasured) -> float:
    """How far the camera is in `now` from where it was in `before`."""
    return float(numpy.linalg.norm(numpy.subtract(now.view[1], before.view[1])))


def is_a_cut(before: FrameMeasured, now: FrameMeasured, length_across_the_scene: float, move_before: float = 0.0) -> bool:
    """Whether the picture of `now` does not go on from that of `before`: another size, scene or
    camera, a camera whose playing started or stopped, or one farther from where it was than it moves in a
    frame, or than one that moved `move_before` to be there does. A camera whose playing begins again goes on where the path ends about where it starts."""
    if (before.extent, before.scene_and_camera) != (now.extent, now.scene_and_camera):
        return True
    if (before.time_code is None) != (now.time_code is None):
        return True
    # The angle between two orientations, by how far each of their axes still points the same way,
    # and, of a sheared camera, whose axes do not turn as one, between the ways they look.
    along_the_same = numpy.sum(axes_of(before.view) * axes_of(now.view), axis=1)
    least = math.cos(math.radians(MOST_DEGREES_TURNED_IN_A_FRAME))
    if (float(along_the_same.sum()) - 1.0) / 2.0 < least or float(along_the_same[2]) < least:
        return True
    # Of a camera at rest, a step says nothing: it is moved by hand, in steps of any length.
    leapt = move_before > 0.0 and moved_between(before, now) > MOST_TIMES_THE_MOVE_BEFORE * move_before
    share = MOST_OF_THE_SCENE_LEAPT_IN_A_FRAME if leapt else MOST_OF_THE_SCENE_MOVED_IN_A_FRAME
    return length_across_the_scene > 0.0 and moved_between(before, now) > share * length_across_the_scene


def length_across(bounds: "tuple[tuple[float, float, float], tuple[float, float, float]] | None") -> float:
    """The length across `bounds`, as `DrawingTextures.bounds` hands it back; 0 for none."""
    return 0.0 if bounds is None else float(numpy.linalg.norm(numpy.subtract(bounds[1], bounds[0])))


def camera_motion_push_constants(view: Any, before: Any) -> bytes:
    """The block the whole picture's motion reads for a picture drawn through `view` after one
    drawn through `before`, `None` for none."""
    origins, directions = rays_of(view)
    clip_before = numpy.array((view if before is None else before)[0], numpy.float64).reshape(4, 4)

    def landed(point: "numpy.ndarray", w: float) -> "list[float]":
        return list(clip_before @ numpy.append(point, w))

    numbers = landed(origins[0], 1.0) + landed(origins[1], 0.0) + landed(origins[2], 0.0)
    numbers += landed(directions[0], 0.0) + landed(directions[1], 0.0) + landed(directions[2], 0.0)
    far = view[4]
    numbers += [far, 0.0 if before is None else 1.0, 0.0, 0.0]
    return struct.pack(CAMERA_MOTION_PUSH_CONSTANT_FORMAT, *numbers)


class SceneMotion:
    """The frame before each frame's motion is measured from, and the pass that makes the whole
    picture's of the surfaces'."""

    def __init__(self, gpu: Any, ring: "NodeOutputTextureRing | None" = None) -> None:
        #: The pictures of the whole picture's motion handed on, through `ring` where there is one
        #: already, and the one this frame draws, which the anti-aliasing reads.
        self.ring = NodeOutputTextureRing(MOTION_FORMAT, DRAWN_AND_SAMPLED_USAGE) if ring is None else ring
        self.whole_picture = ProgramExport(self.ring)
        #: The same of a scene drawn smaller than the picture, which is handed on enlarged from it.
        self.drawn_smaller = ProgramTexture("motion drawn smaller", MOTION_FORMAT, tuple(DRAWN_AND_SAMPLED_USAGE))
        self.kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[MOTION_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=WHOLE_MOTION_FRAGMENT_SLANG,
            push_constant_size=struct.calcsize(CAMERA_MOTION_PUSH_CONSTANT_FORMAT),
            label="scene-render-motion",
        )
        # The last frame drawn, and the one being drawn: a frame planned but never drawn is
        # no frame before.
        self._before: "FrameMeasured | None" = None
        self._now: "FrameMeasured | None" = None
        # How far the camera moved to where the last frame drawn had it, 0 where it was cut to there.
        self._move_before = 0.0
        #: The view the frame before was drawn through, `None` where this frame has none before it.
        self.view_before: Any = None

    def take_up(self, now: FrameMeasured, length_across_the_scene: float) -> None:
        """Measure the frame `now` from the last one drawn, or from none where it was cut to."""
        self._now = now
        before = self._before
        self.view_before = (
            None if before is None or is_a_cut(before, now, length_across_the_scene, self._move_before) else before.view
        )

    def drawn(self) -> None:
        """The frame taken up last was drawn, and is the one before the next."""
        before, now = self._before, self._now
        self._move_before = 0.0
        if before is not None and now is not None and self.view_before is not None:
            self._move_before = moved_between(before, now)
        self._before = now

    def bindings(
        self, records_before: Any, records_changed: bool, shows_anew: "Sequence[int]" = ()
    ) -> "dict[str, Any]":
        """What the depth and normals pass binds beside a draw's own to find each corner in the
        frame before, whose records `records_before` holds where they changed since. `shows_anew`
        is the index of each material a live picture of which changed this frame."""
        assert self._now is not None
        columns, _, _, near, far, _ = self._now.view if self.view_before is None else self.view_before
        width, height = self._now.extent
        settings = (float(records_changed), float(width), float(height), float(self.view_before is not None))
        materials = [*shows_anew, *[-1] * MOST_MATERIAL_PICTURES][:MOST_MATERIAL_PICTURES]
        return {
            RECORDS_BEFORE_BINDING: records_before,
            FRAME_BEFORE_BINDING: PerFrame(struct.pack(FRAME_BEFORE_FORMAT, *columns, *settings, near, far, 0.0, 0.0, *materials)),
        }

    def whole_picture_pass(self, drawn: ProgramTargets, into: Any = None) -> FramePass:
        """The pass drawing the whole picture's motion from what the depth and normals pass left in
        `drawn`, `into` a texture or, for `None`, the picture handed on, timed with it."""
        assert self._now is not None
        return FramePass(
            "depth and normals",
            self.kernel,
            {
                "bindings": {"nearness": drawn[NEARNESS], "surface_motion": drawn[SURFACE_MOTION]},
                "color_targets": [self.whole_picture if into is None else into],
                "extent": ExtentOf(),
                "vertex_count": 3,
                "push_constants": PerFrame(camera_motion_push_constants(self._now.view, self.view_before)),
            },
        )


def depth_vertex_input(vertex_input: "list[dict[str, Any]]") -> "list[dict[str, Any]]":
    """`vertex_input`, with where the frame before had each instance's copy read from its row."""
    corners, instances = vertex_input
    return [corners, {**instances, "attributes": [*instances["attributes"], *WHERE_THE_FRAME_BEFORE_HAD_EACH_COPY]}]
