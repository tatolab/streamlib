# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The depth a material's height map gives its surface, drawn per pixel over a flat triangle.

MaterialX's generator writes no displacement into a pixel shader, so the shader is given the height
map its material's displacement reads, and finds along the eye's ray where that ray first meets the
heights: every image of the material is then read from there, so near parts of the relief hide far
ones and the whole shifts as the camera moves. The same heights are walked towards each light for
the short shadows they cast on each other. A material that reads no normal map is lit by the slope
of its heights.

Where the drawing divides the mesh and moves its corners by the same heights, as
`displaced_surfaces` does, the outline, the depth and the shadows on the rest of the scene are the
relief's, and the ray is walked only around the moved triangle, for the detail finer than it. Any
other triangle stays flat.
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass, field, replace
from pathlib import Path
from typing import Any

from tatolab.sdk import log

from .materialx_shaders import (
    IMAGE_READ,
    PIXEL_UNIFORM_BUFFER,
    RELIEF_HEIGHTS,
    GeneratedMaterialShader,
    generated_shader_of,
    std140_members,
    the_document_at,
    with_its_images_values,
)
from .materialx_soaked_light import soaks, with_the_soaked_light_apart

#: The read of an image at the footprint the flat surface has, in place of `IMAGE_READ`.
_IMAGE_READ_UNDER_A_RELIEF = """static float image_level_bias = 0.0;
static float2x2 image_footprint = float2x2(1.0, 0.0, 0.0, 1.0);
float4 texture(Sampler2D tex, float2 uv) {
    if (!THE_TEXTURES_ARE_READ) return in_place_of_a_texture;
    float2x2 slopes = mul(image_footprint, float2x2(ddx(uv), ddy(uv))) * exp2(image_level_bias);
    return tex.SampleGrad(uv, slopes[0], slopes[1]);
}"""

#: Each value a relief is drawn by, its MaterialX type and what it is where the height map gives
#: none. The height at a point is `relief_scale` times the channel of the map `relief_channel`
#: picks, plus `relief_bias`, in the scene's units along the surface's normal; the map is read at the
#: surface's coordinates times `relief_tiling` less `relief_offset`, over `relief_image_size` and times
#: `relief_tile_size`, as MaterialX's `tiledimage` reads one.
_VALUES: "dict[str, tuple[str, Any]]" = {
    "relief_scale": ("float", 1.0),
    "relief_bias": ("float", 0.0),
    "relief_channel": ("vector4", (1.0, 0.0, 0.0, 0.0)),
    "relief_tiling": ("vector2", (1.0, 1.0)),
    "relief_offset": ("vector2", (0.0, 0.0)),
    "relief_image_size": ("vector2", (1.0, 1.0)),
    "relief_tile_size": ("vector2", (1.0, 1.0)),
}

#: Where the generated shader takes the normal it is lit by, for a material without a normal map.
_NORMAL_LIT_BY = "geomprop_Nworld_out1 = normalize(vd.normalWorld);"

#: The inputs of MaterialX's surface shaders a normal map feeds.
_NORMAL_INPUTS = ("normal", "geometry_normal")

_SLANG_TYPES = {"float": "float", "vector2": "float2", "vector4": "float4"}

#: The inputs of a `tiledimage` that place its image, and the value of a relief each is.
_PLACED_BY = {
    "uvtiling": "relief_tiling",
    "uvoffset": "relief_offset",
    "realworldimagesize": "relief_image_size",
    "realworldtilesize": "relief_tile_size",
}


def generated_material_shader(
    document: Path, material_name: "str | None" = None, see_through: bool = False, given_to_soak: bool = False
) -> GeneratedMaterialShader:
    """The pixel shader MaterialX's Slang generator writes for `material_name` in `document`, or
    its first material, with `see_through` the share of what is behind it the surface covers in alpha, with the relief of its height map, every input of its nodes and the image
    each of its textures is read from a value, so another draws without another shader. An opaque material light soaks into, as it says or is
    `given_to_soak`, keeps that light apart."""
    doc = the_document_at(document)
    shader = generated_shader_of(doc, str(document), material_name, every_input_a_value=True, see_through=see_through)
    material = next(m for m in doc.getMaterialNodes() if material_name is None or m.getName() == material_name)
    if not see_through and soaks(material, shader.pixel_source, given_to_soak):
        shader = with_the_soaked_light_apart(shader)
    return with_its_images_values(with_the_documents_relief(shader, doc, document, material_name, log.warning))


def with_the_documents_relief(
    shader: GeneratedMaterialShader,
    doc: Any,
    document: Path,
    material_name: "str | None",
    warn: "Callable[[str], None]" = lambda _words: None,
) -> GeneratedMaterialShader:
    """`shader`, of `material_name` in `doc` or of its first material, with the relief of the height
    map its displacement reads; as it is where the material has none, and where Scene Render does
    not read the displacement, which `warn` is told."""
    material = next(m for m in doc.getMaterialNodes() if material_name is None or m.getName() == material_name)
    try:
        heights = height_map_of(material)
    except HeightMapNotRead as why:
        warn(f"Scene Render draws the MaterialX material {material.getName()} of {document.name} flat: {why}")
        return shader
    return shader if heights is None else with_a_relief(shader, heights, _reads_a_normal_map(material))


def _reads_a_normal_map(material: Any) -> bool:
    """Whether anything feeds the normal of a surface shader `material` draws."""
    return any(
        (fed := edge.getConnectingElement()) is not None and fed.getName() in _NORMAL_INPUTS
        for edge in material.traverseGraph()
    )


class HeightMapNotRead(Exception):
    """A displacement Scene Render finds no height map in, with why."""


@dataclass(frozen=True)
class HeightMap:
    """Where a material's heights are read: its file, the values that differ from `_VALUES`' own, and
    which of them each input of its document gives, by the input's path."""

    file: str
    file_path: "str | None" = None
    values: "dict[str, Any]" = field(default_factory=dict)
    value_paths: "dict[str, str]" = field(default_factory=dict)


def height_map_of(material: Any) -> "HeightMap | None":
    """The height map the displacement of `material`, a material node of a MaterialX document, reads:
    an `image` or a `tiledimage` at the surface's own coordinates, times the displacement's scale.
    `None` for a material that names no displacement. Raises `HeightMapNotRead` for a displacement
    made any other way."""
    displacement = material.getConnectedNode("displacementshader")
    if displacement is None:
        return None
    if displacement.getCategory() != "displacement":
        raise HeightMapNotRead(f"it is a `{displacement.getCategory()}`, not a `displacement`")
    image = _feeding(displacement.getInput("displacement"))
    if image is None or image.getCategory() not in ("image", "tiledimage") or image.getType() != "float":
        raise HeightMapNotRead("its displacement is no `image` or `tiledimage` of one float")
    coordinates = _feeding(image.getInput("texcoord"))
    if coordinates is not None and coordinates.getCategory() not in ("texcoord", "geompropvalue"):
        raise HeightMapNotRead(f"its image is read at coordinates a `{coordinates.getCategory()}` makes")
    values: "dict[str, Any]" = {}
    paths: "dict[str, str]" = {}
    placed_by = _PLACED_BY if image.getCategory() == "tiledimage" else {}
    for node, names in ((displacement, {"scale": "relief_scale"}), (image, placed_by)):
        for name, value in names.items():
            given = node.getInput(name)
            if given is not None and _feeding(given) is not None:
                raise HeightMapNotRead(f"a node feeds its `{name}`")
            held_by = _held_by(given)
            paths[held_by.getNamePath() if held_by is not None else f"{node.getNamePath()}/{name}"] = value
            if held_by is not None and held_by.getValue() is not None:
                number = held_by.getValue()
                values[value] = tuple(number.asTuple()) if hasattr(number, "asTuple") else float(number)
    file = _held_by(image.getInput("file"))
    if file is None or not file.getValueString():
        raise HeightMapNotRead("its image names no file")
    return HeightMap(file.getResolvedValueString(), file.getNamePath(), values, paths)


def _feeding(given: Any) -> Any:
    """The node connected to the input `given`, through the output of a node graph, or `None`."""
    if given is None:
        return None
    if (interface := given.getInterfaceInput()) is not None:
        return _feeding(interface)
    return given.getConnectedNode()


def _held_by(given: Any) -> Any:
    """The input that holds `given`'s value: itself, or the input of the node graph around it that
    its interface names."""
    if given is None:
        return None
    interface = given.getInterfaceInput()
    return _held_by(interface) if interface is not None else given


def with_a_relief(
    shader: GeneratedMaterialShader, heights: HeightMap, has_a_normal_map: bool
) -> GeneratedMaterialShader:
    """`shader` with the values and texture of a relief read from `heights`, and the Slang that draws
    it, which `scene_render_fragment` runs. Unless it `has_a_normal_map`, which holds the same bumps,
    it is lit by the slope of the heights. A shader that reads nothing at the surface's coordinates
    has nothing for a relief to shift, and is left as it is."""
    if "texcoord_0" not in shader.vertex_data_struct:
        return shader
    source = shader.pixel_source.replace(IMAGE_READ, _IMAGE_READ_UNDER_A_RELIEF, 1)
    if not has_a_normal_map:
        source = source.replace(_NORMAL_LIT_BY, "geomprop_Nworld_out1 = relief_lit_normal();")
    opened = source.index(f"cbuffer {PIXEL_UNIFORM_BUFFER}")
    closed = source.index("}", source.index("{", opened))
    ended = source.index(";", closed) + 1 if source[closed + 1 :].lstrip().startswith(";") else closed + 1
    declared = "".join(f"    uniform {_SLANG_TYPES[kind]} {name};\n" for name, (kind, _) in _VALUES.items())
    source = (
        f"{source[:opened]}Sampler2D {RELIEF_HEIGHTS};\n{source[opened:closed]}{declared}{source[closed:ended]}\n"
        f"{RELIEF_SLANG}{source[ended:]}"
    )
    members = [(member.name, member.type_name, member.value) for member in shader.uniforms.members]
    members += [(name, kind, heights.values.get(name, value)) for name, (kind, value) in _VALUES.items()]
    by_input = dict(shader.members_by_input)
    paths = {**heights.value_paths, **({heights.file_path: RELIEF_HEIGHTS} if heights.file_path else {})}
    for path, name in paths.items():
        by_input[path] = (*by_input.get(path, ()), name)
    return replace(
        shader,
        pixel_source=source,
        textures={**shader.textures, RELIEF_HEIGHTS: heights.file},
        uniforms=std140_members(members),
        members_by_input=by_input,
    )


#: What walks the eye's ray and each light's over the heights `relief_height_at` answers. Lengths
#: along the surface are held in pixels of the picture, which its slopes take to the surface's
#: coordinates: exact over a flat triangle, whatever its tangents are.
RELIEF_WALK_SLANG = """
// Whether the fragment's relief is large enough in the picture to be drawn.
static bool relief_is_drawn = false;
// The side of the triangle the eye sees, and which way along it the heights stand.
static float3 relief_normal;
static float relief_outward;
// What a direction along the surface is dotted with for how many pixels across and down it runs,
// and how the surface's coordinates change over each.
static float3 relief_across;
static float3 relief_down;
static float4 relief_slopes;
// The least and the greatest height, and the height and the coordinates of the point the eye sees.
static float relief_least;
static float relief_most;
static float relief_found;
static float2 relief_seen_at;

// How the surface's coordinates change along `direction`, for each unit of height a ray that way
// climbs. A ray lower than `least_climb` is taken to climb that much, which bounds how far it runs.
float2 relief_shift_along(float3 direction, float least_climb, out float pixels) {
    float climb = dot(direction, relief_normal);
    float3 along = (direction - relief_normal * climb) / max(climb, least_climb);
    float2 moved = float2(dot(along, relief_across), dot(along, relief_down));
    pixels = length(moved);
    return moved.x * relief_slopes.xy + moved.y * relief_slopes.zw;
}

// The height at `coordinates` on the side the eye sees, between the least and the greatest.
float relief_height_seen(float2 coordinates) {
    return clamp(relief_outward * relief_height_at(coordinates), relief_least, relief_most);
}

// The coordinates of the point of the relief the eye sees through a flat surface at `coordinates`,
// which change by `slopes` from one pixel to the next, where the surface's place changes by
// `world_across` and `world_down`. The ray towards `eye` is walked down from the greatest height in
// steps of about a pixel, and the step that passes under the heights is narrowed. `displaced` is how
// far the surface was moved out along `surface_normal` there already, and 1 where its mesh is
// moved: the ray is then walked from a quarter of the relief before the moved surface to as far
// behind it, and meets the surface itself where it meets no height between.
float2 relief_coordinates(float2 coordinates, float4 slopes, float3 world_across, float3 world_down,
                          float3 surface_normal, float3 eye, float2 displaced) {
    relief_is_drawn = false;
    float3 face = cross(world_across, world_down);
    float pixel_area = length(face);
    if (pixel_area <= 0.0) return coordinates;
    relief_normal = dot(face, eye) < 0.0 ? -face / pixel_area : face / pixel_area;
    relief_outward = dot(surface_normal, relief_normal) < 0.0 ? -1.0 : 1.0;
    float2 ends = relief_outward * float2(relief_bias, relief_bias + relief_scale);
    relief_least = min(ends.x, ends.y);
    relief_most = max(ends.x, ends.y);
    float range = relief_most - relief_least;
    if (range * range < 0.0625 * pixel_area) return coordinates;
    // A moved triangle leans; the heights stand on the surface it was moved from.
    bool is_displaced = displaced.y > 0.5;
    if (is_displaced) relief_normal = surface_normal * relief_outward;
    float corner = dot(world_across, cross(world_down, relief_normal));
    if (abs(corner) < 1e-3 * pixel_area) return coordinates;
    relief_is_drawn = true;
    relief_across = cross(world_down, relief_normal) / corner;
    relief_down = cross(relief_normal, world_across) / corner;
    relief_slopes = slopes;

    float pixels;
    float2 shift = relief_shift_along(eye, 0.1, pixels);
    float moved_to = is_displaced ? relief_outward * displaced.x : 0.0;
    // Where the ray meets the surface the heights stand on.
    coordinates -= shift * moved_to;
    float top = is_displaced ? min(relief_most, moved_to + 0.25 * range) : relief_most;
    range = top - (is_displaced ? max(relief_least, moved_to - 0.25 * range) : relief_least);
    float above = top, below = top;
    float gap_above = top - relief_height_seen(coordinates + shift * top), gap_below = gap_above;
    bool starts_above = gap_above > 0.0;
    int steps = clamp(int(ceil(range * pixels)), 1, 48);
    for (int walked = 1; walked <= steps && gap_below > 0.0; walked++) {
        above = below;
        gap_above = gap_below;
        below = top - range * float(walked) / float(steps);
        gap_below = below - relief_height_seen(coordinates + shift * below);
    }
    // The ray crosses the heights between the last two points walked.
    for (int narrowed = 0; narrowed < 2 && gap_below < 0.0; narrowed++) {
        float between = lerp(above, below, gap_above / max(gap_above - gap_below, 1e-12));
        float gap = between - relief_height_seen(coordinates + shift * between);
        if (gap > 0.0) { above = between; gap_above = gap; } else { below = between; gap_below = gap; }
    }
    relief_found = gap_below < 0.0 ? lerp(above, below, gap_above / max(gap_above - gap_below, 1e-12)) : below;
    if (is_displaced && (!starts_above || gap_below > 0.0)) relief_found = moved_to;
    relief_seen_at = coordinates + shift * relief_found;
    return relief_seen_at;
}

// The normal of heights that climb by `climbs` from one pixel to the next across and down, standing
// on a surface of `surface_normal` whose place changes by `world_across` and `world_down` there.
float3 relief_normal_climbing(float2 climbs, float3 surface_normal, float3 world_across, float3 world_down) {
    float corner = dot(world_across, cross(world_down, surface_normal));
    if (abs(corner) < 1e-3 * length(cross(world_across, world_down))) return surface_normal;
    float3 climb = climbs.x * cross(world_down, surface_normal) + climbs.y * cross(surface_normal, world_across);
    return normalize(surface_normal - climb / corner);
}

// How much of a light towards `light` reaches the point of the relief the eye sees past the heights
// around it: 1 where none stands in its way, down to 0 behind one by a twelfth of the relief.
float relief_shadow(float3 light) {
    if (!relief_is_drawn || dot(light, relief_normal) <= 0.0) return 1.0;
    float pixels;
    float2 shift = relief_shift_along(light, 0.05, pixels);
    float climbed = relief_most - relief_found;
    if (climbed * pixels < 0.5) return 1.0;
    int steps = clamp(int(ceil(climbed * pixels)), 4, 24);
    float standing_in_the_way = 0.0;
    for (int walked = 1; walked < steps; walked++) {
        float rise = climbed * float(walked) / float(steps);
        standing_in_the_way = max(
            standing_in_the_way, relief_height_seen(relief_seen_at + shift * rise) - (relief_found + rise));
    }
    return 1.0 - saturate(12.0 * standing_in_the_way / (relief_most - relief_least));
}
"""

#: How the heights are read, at the level of detail the flat surface shows them at, and how the
#: relief is found from what the fragment is handed.
_RELIEF_READ_SLANG = f"""
static float relief_level = 0.0;
// Where the fragment lies, for the slope of the heights there.
static float3 relief_surface_normal;
static float3 relief_world_across;
static float3 relief_world_down;
static float4 relief_flat_slopes;
static float2 relief_texels;
static float2 relief_coordinates_seen;

// The height map's own coordinates at the surface's, as MaterialX's `tiledimage` places an image.
float2 relief_map_coordinates(float2 coordinates) {{
    return (coordinates * relief_tiling - relief_offset) / relief_image_size * relief_tile_size;
}}

// The height at `at`, in the map's own coordinates.
float relief_height_in_the_map(float2 at) {{
    float4 texel = {RELIEF_HEIGHTS}.SampleLevel(float2(at.x, 1.0 - at.y), relief_level);
    return relief_scale * dot(texel, relief_channel) + relief_bias;
}}

float relief_height_at(float2 coordinates) {{
    return relief_height_in_the_map(relief_map_coordinates(coordinates));
}}

// The normal of the relief at the point the eye sees, from the heights two texels to each side of it
// at the level they are read at: nearer ones would show the steps of a map of 8 bits as ripples.
float3 relief_lit_normal() {{
    if (!THE_TEXTURES_ARE_READ) return relief_surface_normal;
    float2 at = relief_map_coordinates(relief_coordinates_seen);
    float2 apart = min(2.0 * exp2(max(relief_level, 0.0)) / relief_texels, 0.25);
    float2 climb = float2(
        relief_height_in_the_map(at + float2(apart.x, 0.0)) - relief_height_in_the_map(at - float2(apart.x, 0.0)),
        relief_height_in_the_map(at + float2(0.0, apart.y)) - relief_height_in_the_map(at - float2(0.0, apart.y))) / (2.0 * apart);
    climb *= relief_tiling / relief_image_size * relief_tile_size;
    float2 climbs = float2(dot(climb, relief_flat_slopes.xy), dot(climb, relief_flat_slopes.zw));
    return relief_normal_climbing(climbs, relief_surface_normal, relief_world_across, relief_world_down);
}}

// The coordinates every image of the material is read at for the fragment at `coordinates` and
// `world`, seen towards `eye`, on a surface moved as `displaced` says.
float2 relief_reaching(float2 coordinates, float3 world, float3 surface_normal, float3 eye, float2 displaced) {{
    relief_surface_normal = surface_normal;
    if (!THE_TEXTURES_ARE_READ) return coordinates;
    float4 slopes = float4(ddx(coordinates), ddy(coordinates));
    uint width, height;
    {RELIEF_HEIGHTS}.GetDimensions(width, height);
    float2 texels = float2(width, height) * relief_tiling / relief_image_size * relief_tile_size;
    float2 across = slopes.xy * texels, down = slopes.zw * texels;
    relief_level = 0.5 * log2(max(max(dot(across, across), dot(down, down)), 1e-12)) + image_level_bias;
    relief_world_across = ddx(world);
    relief_world_down = ddy(world);
    relief_flat_slopes = slopes;
    relief_texels = float2(width, height);
    float2 seen = relief_coordinates(
        coordinates, slopes, relief_world_across, relief_world_down, surface_normal, eye, displaced);
    relief_coordinates_seen = seen;
    // Each image is read at the footprint the flat surface has, not at one spanning the edges
    // between a near part of the relief and a far one.
    float2 seen_across = ddx(seen), seen_down = ddy(seen);
    float area = seen_across.x * seen_down.y - seen_across.y * seen_down.x;
    if (relief_is_drawn && abs(area) > 1e-3 * length(seen_across) * length(seen_down)) {{
        float2x2 undone = float2x2(seen_down.y, -seen_across.y, -seen_down.x, seen_across.x) / area;
        image_footprint = mul(float2x2(slopes.xy, slopes.zw), undone);
    }}
    return seen;
}}
"""

RELIEF_SLANG = _RELIEF_READ_SLANG + RELIEF_WALK_SLANG
