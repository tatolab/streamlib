# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The formats, usages and color of what a Scene Render draws into and hands on, and the vertex
layout every pass drawing its scene reads."""

from __future__ import annotations

from tatolab.sdk import ColorInfo

from . import _native
from .scene_render_instances import INSTANCE_INPUT

RENDER_TEXTURE_FORMAT = "rgba8_unorm"
DEPTH_TEXTURE_FORMAT = "r32_float"
#: One corner as `DrawingTextures.vertices` lays it out: its position and mesh's index, normal,
#: texture coordinates, triangle's front, the index of its mesh's point, and its tangent; then
#: each instance's row of the instances buffer.
VERTEX_INPUT = [
    {
        "stride": 4 * _native.DrawingTextures.FLOATS_PER_CORNER,
        "attributes": [
            {"location": 0, "format": "rgba32_float", "offset": 0},
            {"location": 1, "format": "rgb32_float", "offset": 16},
            {"location": 2, "format": "rg32_float", "offset": 28},
            {"location": 3, "format": "rgb32_float", "offset": 36},
            {"location": 4, "format": "r32_float", "offset": 52},
            {"location": 5, "format": "r32_float", "offset": 48},
            {"location": 6, "format": "rgba32_float", "offset": 56},
        ],
        "input_rate": "vertex",
    },
    INSTANCE_INPUT,
]
#: Drawn into, then read by the next node in its own process.
DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
#: The depth picture is drawn into a target of this node's own, since a device may have no
#: render-target layout another process can import for `r32_float`, then copied into a texture
#: of the usage a depth picture crosses processes with, as Estimate depth hands its own on.
DEPTH_DRAWN_USAGE = ["render_attachment", "texture_binding"]
DEPTH_HANDED_ON_USAGE = ["storage_binding", "texture_binding"]
DEPTH_ATTACHMENT_FORMAT = "depth32_float"
#: The pick pass draws each pixel's mesh, its index plus one, and the copy of an instanced object
#: it is, plus one, into a target of this format, whose one pixel under the pick is read back.
PICK_TEXTURE_FORMAT = "rgba32_float"
DEPTH_ATTACHMENT_USAGE = ["depth_attachment"]

#: The color pass lays a camera card's shadow, and a surface whose blended material is partly
#: transparent, over what is drawn before it; everything else it draws is opaque. What it draws
#: is premultiplied by its coverage, so clear glass that covers nothing still adds its reflection.
COLOR_BLEND = {
    "src_color_factor": "one",
    "dst_color_factor": "one_minus_src_alpha",
    "src_alpha_factor": "one",
    "dst_alpha_factor": "one_minus_src_alpha",
}

#: The color picture: the tone map writes sRGB-encoded values into a unorm texture.
SCENE_RENDER_COLOR = ColorInfo(primaries="bt709", transfer="srgb", range="full")

#: The scene-linear picture: the light reaching the camera, scaled by exposure, with the
#: backdrop and the light wrap laid in as the tone map lays them, but neither tone mapped nor
#: encoded, for an output transform to take to a display.
SCENE_LINEAR_FORMAT = "rgba16_float"
SCENE_LINEAR_DESCRIPTION = (
    "The same picture before it is tone mapped: the light reaching the camera, scaled "
    "by `exposure`, in 16-bit float, named as Linear Rec.709. Link it to an Output "
    "transform to take it to a display through an OCIO view"
)
#: Scene Render's working space: its textures, light colors and display colors are in the
#: sRGB primaries, decoded to light.
SCENE_LINEAR_COLOR = ColorInfo(primaries="bt709", transfer="linear", range="full", space="Linear Rec.709 (sRGB)")
