# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A USD Preview Surface as a MaterialX document of MaterialX's own `UsdPreviewSurface` node, and a
glTF file's material as one of its `gltf_pbr`.

Each texture read becomes MaterialX's own `UsdUVTexture` node feeding the input it reads into, and
every value, the textures' scale, bias, wrap and placement included, is a value of the shader's `cbuffer`, so
two surfaces whose textures feed the same inputs the same way share one shader, and a surface's
values change without another. Its shader is changed in four ways beyond what every MaterialX
material's is:

- each texture is the drawing's image at an index the `cbuffer` holds, so one shader draws every
  surface of its shape;
- light passing through a transmissive surface is how much of what lies behind it shows, written
  into alpha for the blend to lay the surface over it with, as MaterialX's own opacity method for
  transmission does, rather than the dome's light bent through it;
- the share of the sky the surface sees, its own occlusion times the ambient occlusion, dims the dome's light it scatters, and its reflection only by the color pass's
  `specular_occlusion`;
- the surface's own color is multiplied by a copy's, and by the color a mesh bound to no material is
  shown in.
"""

from __future__ import annotations

import dataclasses
import importlib
import re
import struct
from typing import Any, Callable, Iterable, Mapping, NamedTuple

from .materialx_relief import HeightMap, with_a_relief
from .materialx_shaders import (
    ENVIRONMENT_TEXTURES,
    PIXEL_UNIFORM_BUFFER,
    RELIEF_HEIGHTS,
    GeneratedMaterialShader,
    MaterialXShaderNotGenerated,
    generated_shader_of,
    the_standard_libraries,
    with_its_images_values,
)

class SurfaceModel(NamedTuple):
    """One of MaterialX's surface nodes the drawing's materials are translated to."""

    #: Each input a material gives the node, by the node's name for it, and its MaterialX type.
    input_types: "dict[str, str]"
    #: Each input that takes a normal of the scene, which the material gives along the surface.
    normals_in_the_scene: "tuple[str, ...]"
    #: Where the node's implementation takes the surface's own occlusion among its parameters.
    occlusion_parameter: str
    #: The share of each color the surface scatters, as the implementation's parameters say it.
    scattered: str
    #: The function that implements the node, and its parameter holding the surface's own color.
    implementation: str
    color_parameter: str
    #: What has to hold for the light each part of the implementation sends back to count, in the
    #: implementation's own terms, by the part's name.
    counts_where: "dict[str, str]"


#: The surface node's name in each document, which its inputs' paths and values' names start
#: with, unlike any name the Slang around the shader declares.
SURFACE = "usd_preview_surface"

#: The material node's name in each document.
MATERIAL = "preview_surface"

#: Each surface node the drawing's materials are translated to, by its MaterialX category.
SURFACE_MODELS = {
    "UsdPreviewSurface": SurfaceModel(
        {
            "diffuseColor": "color3",
            "emissiveColor": "color3",
            "useSpecularWorkflow": "integer",
            "specularColor": "color3",
            "metallic": "float",
            "roughness": "float",
            "clearcoat": "float",
            "clearcoatRoughness": "float",
            "opacity": "float",
            "opacityMode": "integer",
            "opacityThreshold": "float",
            "ior": "float",
            "normal": "vector3",
            "occlusion": "float",
        },
        (),
        "float displacement, float occlusion, out surfaceshader out1)",
        "diffuseColor * (1.0 - metallic)",
        "IMP_UsdPreviewSurface_surfaceshader",
        "diffuseColor",
        {
            "specular_bsdf1_out": "useSpecularWorkflow != 0",
            "specular_bsdf2_out": "useSpecularWorkflow == 0 && metallic < 1.0",
            "metalness_metal_bsdf_out": "useSpecularWorkflow == 0",
        },
    ),
    "gltf_pbr": SurfaceModel(
        {
            "base_color": "color3",
            "metallic": "float",
            "roughness": "float",
            "normal": "vector3",
            "occlusion": "float",
            "transmission": "float",
            "specular": "float",
            "specular_color": "color3",
            "sheen_color": "color3",
            "sheen_roughness": "float",
            "ior": "float",
            "alpha": "float",
            "alpha_mode": "integer",
            "alpha_cutoff": "float",
            "clearcoat": "float",
            "clearcoat_roughness": "float",
            "clearcoat_normal": "vector3",
            "emissive": "color3",
            "thickness": "float",
        },
        ("normal", "clearcoat_normal"),
        "float3 tangent, float occlusion, float transmission,",
        "base_color * (1.0 - metallic) * (1.0 - transmission)",
        "IMPL_gltf_pbr_surfaceshader",
        "base_color",
        {
            "metal_bsdf_out": "metallic > 0.0",
            "reflection_bsdf_out": "metallic < 1.0",
            "transmission_bsdf_out": "metallic < 1.0",
            "diffuse_bsdf_out": "metallic < 1.0",
        },
    ),
}

#: The input of a material that gives its heights, which a relief draws and no surface node takes.
DISPLACEMENT = "displacement"

#: What MaterialX's `UsdUVTexture` numbers each way a texture repeats past its edges as.
_WRAP_NUMBERS = {"black": 0, "clamp": 1, "repeat": 2, "mirror": 3}

#: The color space MaterialX reads an sRGB-encoded image in.
_SRGB = "srgb_texture"

#: Where the ambient occlusion lets a surface's own dimming of the dome's light through.
_OCCLUSION_LINE = "occlusion = lerp(1.0, texture(u_ambOccMap, ambOccUv).x, u_ambOccGain);"

#: The texture MaterialX reads ambient occlusion from, which `_OCCLUSION_LINE` takes the place of.
_OCCLUSION_MAP = "u_ambOccMap"

#: The surface's own occlusion as each implementation takes it, and as it is renamed so the dimming
#: of the dome's light reads it past the loop's own `occlusion`.
_OCCLUSION_PARAMETER = "float occlusion,"
_RENAMED_OCCLUSION_PARAMETER = "float surface_occlusion_input,"

#: Where the generator lays the light the view direction passes through the surface into.
_TRANSMISSION_SECTION = "// Calculate the BSDF transmission for viewing direction"

#: How much of the dome's reflected light the surface's share of the sky lets through, as
#: `scene_render_fragment` takes it within MaterialX's prefiltered reflection, where `NdotV` and
#: `avgAlpha` are the reflection's: the scene's own reflected light is left whole.
DOME_REFLECTION_OCCLUSION = "specular_occlusion(NdotV, sky_visible, avgAlpha)"
#: How much of the dome's light the surface scatters its share of the sky lets through.
DOME_SCATTER_OCCLUSION = "sky_visible"

#: The Slang the fragment reads the ambient occlusion with: where the fragment is in the picture
#: and how far ahead, which its entry point keeps, and the share of the sky the surface sees.
OCCLUSION_DECLARATIONS = """static float4 fragment_clip_position;
static float fragment_camera_depth;
static float sky_visible = 1.0;
// What the surface's own color is multiplied by: a copy's color, and the color a mesh bound to no
// material is shown in.
static float3 surface_tint = float3(1.0, 1.0, 1.0);
"""

#: The most surfaces one draw holds the values of, where its shape asks for no other number.
MOST_SURFACES_A_DRAW = 16

#: The most bytes a `cbuffer` holds on every GPU the runtime draws on.
_MOST_UNIFORM_BYTES = 16384

#: Where the `cbuffer`'s first set of a surface's values starts, after how many sets it holds.
_SLOTS_OFFSET = 16

#: What reads a value of the surface drawn, before the value's name.
READ_FROM_ITS_SLOT = "pixel_values[drawn_slot]."

#: The bytes the index of one surface's material takes after the sets, four of them to a register.
_MATERIAL_BYTES = 4
_REGISTER_BYTES = 16

#: The line of the entry point that finds which slot of the `cbuffer` its surface's values are in.
SLOT_ENTRY_LINE = "    drawn_slot = slot_of_the_material(material_of(fragment));\n"

#: The lines of the entry point that keep where the fragment is for the ambient occlusion, which slot
#: of the `cbuffer` its surface's values are in, and what its color is multiplied by.
OCCLUSION_ENTRY_LINES = (
    "    fragment_clip_position = fragment.clip_position;\n    fragment_camera_depth = fragment.camera_depth;\n"
    f"{SLOT_ENTRY_LINE}"
    "    surface_tint = material_of(fragment) < 0 ? fragment.tint * fragment.display_color : fragment.tint;\n"
)


def is_textured(value: object) -> bool:
    """Whether an input of a surface, as `DrawingTextures.preview_surface_materials` names it, is
    a texture read rather than a value."""
    return isinstance(value, dict)


class TextureFed(NamedTuple):
    """How a texture feeds an input of a surface: what its read depends on beside values."""

    name: str
    #: The channel it takes, or `rgb`, and whether it is read as sRGB.
    channel: str
    srgb: bool
    #: Whether it is read at the second of its surface's sets of texture coordinates.
    second_set: bool = False
    #: Whether those are scaled, turned and moved on it, by values of the shader's.
    placed: bool = False


#: Texture coordinates placed on a texture as they are, as `TexturePlacement` in Rust: what they are
#: dotted with for where they are across the image and up it, and how far that is moved.
AS_THEY_ARE = ((1.0, 0.0), (0.0, 1.0), (0.0, 0.0))


class SurfaceShape(NamedTuple):
    """What the shader of a material depends on beside whether it is laid over what is behind it."""

    #: How each input a texture feeds is fed.
    textures: "tuple[TextureFed, ...]"
    #: The surface node it draws through, of `SURFACE_MODELS`.
    model: str
    #: Whether what is behind it shows bent through it as glass.
    glass: bool
    #: The most surfaces one draw of it holds the values of, fewer where their values are large.
    slots: int = MOST_SURFACES_A_DRAW


def shape_of(material: "dict[str, Any]") -> SurfaceShape:
    """The shape of `material`, as `DrawingTextures.preview_surface_materials` names it."""
    textures = tuple(
        TextureFed(
            name,
            value["channel"],
            bool(value["srgb"]),
            bool(value.get("second_set")),
            value.get("placement") is not None,
        )
        for name, value in sorted(material["inputs"].items())
        if is_textured(value)
    )
    return SurfaceShape(textures, material["model"], material["glass"])


#: What a glTF file's material calls each input a Scene's contents show by a Preview Surface's name.
_GLTF_NAMES = {"diffuseColor": "base_color", "emissiveColor": "emissive", "opacity": "alpha"}

#: The inputs that say what shows through a surface, which decides how the drawing lays its meshes
#: out, so a picture feeds one only where a texture does already.
_LAYS_THE_MESH_OUT = ("opacity", "alpha", "transmission")


def fed_by_pictures(
    material: "dict[str, Any]", pictures: "Mapping[tuple[str, str], int]", warn: "Callable[[str], None]"
) -> "dict[str, Any]":
    """`material`, as `DrawingTextures.preview_surface_materials` names it, each of its inputs
    `pictures` names, by the material's path and the input's name, fed by the image it holds: read
    as the texture feeding the input is, or for one with a value, a color as sRGB, a number from
    its red channel and a normal as a normal map holds it. An input no picture feeds is warned of."""
    fed: "dict[str, Any]" = {}
    model = SURFACE_MODELS[material["model"]]
    for (path, shown_as), image in pictures.items():
        if path != material["path"]:
            continue
        name = shown_as if shown_as in model.input_types else _GLTF_NAMES.get(shown_as, shown_as)
        # A material that lets light through shows its opacity as what it does not transmit.
        if shown_as == "opacity" and material["model"] == "gltf_pbr" and material["glass"]:
            name = "transmission"
        held, input_type = material["inputs"].get(name), model.input_types.get(name)
        if is_textured(held):
            fed[name] = {**held, "image": image}
        elif input_type not in ("color3", "float", "vector3") or name in _LAYS_THE_MESH_OUT:
            warn(f"Scene Render feeds no picture into {shown_as!r} of {path}: it is no input a picture feeds")
        else:
            of_a_normal = input_type == "vector3"
            fed[name] = {
                "image": image,
                "channel": "r" if input_type == "float" else "rgb",
                "scale": [2.0] * 4 if of_a_normal else [1.0] * 4,
                "bias": [-1.0] * 4 if of_a_normal else [0.0] * 4,
                "srgb": input_type == "color3",
                "wrap": ("repeat", "repeat"),
            }
    return {**material, "inputs": {**material["inputs"], **fed}} if fed else material


def texture_node(input_name: str) -> str:
    """The name of the `UsdUVTexture` node that feeds `input_name`."""
    return f"{input_name}_texture"


def preview_surface_document(textures: "tuple[TextureFed, ...]", model: str = "UsdPreviewSurface") -> Any:
    """The MaterialX document of a surface node of `model` whose inputs `textures` names are each fed
    by a `UsdUVTexture`; a texture taking one channel into a color or a
    normal is spread over its components. `DISPLACEMENT`'s feeds no input of it."""
    mx: Any = importlib.import_module("MaterialX")
    libraries, _search_path = the_standard_libraries(mx)
    doc = mx.createDocument()
    doc.importLibrary(libraries)
    # An input left out takes its node definition's value, which the shader holds as one of its
    # values like every other.
    surface = doc.addNode(model, SURFACE, "surfaceshader")
    input_types = SURFACE_MODELS[model].input_types
    for fed_by in textures:
        name, channel, srgb = fed_by.name, fed_by.channel, fed_by.srgb
        if name == DISPLACEMENT:
            continue
        if name not in input_types:
            raise MaterialXShaderNotGenerated(f"a surface of `{model}` takes no input `{name}`")
        texture = doc.addNode("UsdUVTexture", texture_node(name), "multioutput")
        file = texture.addInput("file", "filename")
        file.setValueString(name)
        if srgb:
            file.setColorSpace(_SRGB)
        if fed_by.second_set or fed_by.placed:
            texture.addInput("st", "vector2").setNodeName(_coordinates_of(doc, fed_by).getName())
        input_type = input_types[name]
        fed = surface.addInput(name, input_type)
        if input_type == "float":
            fed.setNodeName(texture.getName())
            fed.setOutputString("r" if channel == "rgb" else channel)
            continue
        if channel == "rgb" and input_type == "color3":
            if srgb:
                fed.setNodeName(_scaled_once_linear(doc, name, texture).getName())
                continue
            fed.setNodeName(texture.getName())
            fed.setOutputString("rgb")
            continue
        taken_type = "color3" if channel == "rgb" else "float"
        spread = doc.addNode("convert", f"{name}_spread", input_type)
        spread_in = spread.addInput("in", taken_type)
        spread_in.setNodeName(texture.getName())
        spread_in.setOutputString(channel)
        if name in SURFACE_MODELS[model].normals_in_the_scene:
            spread = _turned_with_the_surface(doc, name, spread)
        fed.setNodeName(spread.getName())
    doc.addMaterialNode(MATERIAL, surface)
    return doc


def _coordinates_of(doc: Any, texture: TextureFed) -> Any:
    """The node giving the coordinates `texture` is read at: those of its set, scaled, turned and
    moved where they are placed on it."""
    name = texture.name
    coordinates = doc.addNode("texcoord", f"{name}_coordinates", "vector2")
    coordinates.addInput("index", "integer").setValue(int(texture.second_set))
    if not texture.placed:
        return coordinates
    turned = doc.addNode("combine2", f"{name}_turned", "vector2")
    across, up, _ = AS_THEY_ARE
    for into, axis, row in (("in1", "across", across), ("in2", "up", up)):
        along = doc.addNode("dotproduct", f"{name}_{axis}", "float")
        along.addInput("in1", "vector2").setNodeName(coordinates.getName())
        along.addInput("in2", "vector2").setValueString(f"{row[0]}, {row[1]}")
        turned.addInput(into, "float").setNodeName(along.getName())
    moved = doc.addNode("add", f"{name}_moved", "vector2")
    moved.addInput("in1", "vector2").setNodeName(turned.getName())
    moved.addInput("in2", "vector2").setValueString("0, 0")
    return moved


def _scaled_once_linear(doc: Any, name: str, texture: Any) -> Any:
    """The node giving the linear color the node `texture` reads for the input `name` times its scale
    and plus its bias: MaterialX takes a `UsdUVTexture`'s color from sRGB to linear only past the
    scale and bias of its own, and Preview Surface's are of the linear color."""
    scaled = doc.addNode("multiply", f"{name}_scaled", "color3")
    linear = scaled.addInput("in1", "color3")
    linear.setNodeName(texture.getName())
    linear.setOutputString("rgb")
    biased = doc.addNode("add", f"{name}_biased", "color3")
    biased.addInput("in1", "color3").setNodeName(scaled.getName())
    return biased


def _turned_with_the_surface(doc: Any, name: str, along_the_surface: Any) -> Any:
    """The node giving the normal the node `along_the_surface` gives for the input `name` as a normal
    of the scene, as `UsdPreviewSurface` turns its own: `normalmap` takes it from 0 to 1."""
    halved = doc.addNode("multiply", f"{name}_halved", "vector3")
    halved.addInput("in1", "vector3").setNodeName(along_the_surface.getName())
    halved.addInput("in2", "float").setValue(0.5)
    raised = doc.addNode("add", f"{name}_raised", "vector3")
    raised.addInput("in1", "vector3").setNodeName(halved.getName())
    raised.addInput("in2", "float").setValue(0.5)
    turned = doc.addNode("normalmap", f"{name}_in_the_scene", "vector3")
    turned.addInput("in", "vector3").setNodeName(raised.getName())
    return turned


def generated_preview_surface_shader(
    textures: "tuple[TextureFed, ...]",
    see_through: bool,
    model: str = "UsdPreviewSurface",
    most: int = MOST_SURFACES_A_DRAW,
) -> GeneratedMaterialShader:
    """The pixel shader MaterialX's Slang generator writes for a surface of `model` whose
    `textures` `SurfaceShape` names, every input a value of its `cbuffer` and each texture the drawing's image at an index a value
    of its own holds, `{texture}_image`; with `see_through`, the share of what is behind it the
    surface covers in alpha. The light passing through it is that share, and the dome's light it
    scatters is dimmed by the share of the sky it sees; the dome's light it reflects is dimmed by
    `DOME_REFLECTION_OCCLUSION` where `scene_render_fragment` reads it. It holds the values of up to
    `most` surfaces."""
    shader = generated_shader_of(
        preview_surface_document(textures, model),
        f"a surface of `{model}`",
        MATERIAL,
        every_input_a_value=True,
        dimmed_by_occlusion=True,
        see_through=see_through,
    )
    read_from_images = {texture.name for texture in textures}
    if DISPLACEMENT in read_from_images:
        shader = with_a_relief(shader, HeightMap(DISPLACEMENT), has_a_normal_map="normal" in read_from_images)
    source = _transmission_as_coverage(shader.pixel_source)
    source = _occlusion_dims_the_dome(source, SURFACE_MODELS[model])
    source = _colored_by_the_tint(source, SURFACE_MODELS[model])
    source = _without_what_counts_for_nothing(source, SURFACE_MODELS[model])
    read = {name: file for name, file in shader.textures.items() if name != _OCCLUSION_MAP}
    source = source.replace(f"Sampler2D {_OCCLUSION_MAP};\n", "", 1)
    return with_a_slot_for_each_surface(
        with_its_images_values(dataclasses.replace(shader, pixel_source=source, textures=read)), most
    )


def with_a_slot_for_each_surface(
    shader: GeneratedMaterialShader, most: int = MOST_SURFACES_A_DRAW
) -> GeneratedMaterialShader:
    """`shader` holding the values of up to `most` surfaces, or as many as a `cbuffer` has room for,
    each read by the material of the fragment drawn, whose slot `SLOT_ENTRY_LINE` finds."""
    fitting = (_MOST_UNIFORM_BYTES - _SLOTS_OFFSET - _REGISTER_BYTES) // (shader.uniforms.size + _MATERIAL_BYTES)
    slots = max(1, min(most, fitting))
    return dataclasses.replace(shader, pixel_source=_values_for_each_slot(shader.pixel_source, slots), slots=slots)


def values_of_a_draw(shader: GeneratedMaterialShader, values: "dict[int, bytes]") -> bytes:
    """The bytes of the `cbuffer` of a draw through `shader` of the surfaces whose values `values`
    holds by their material's index, each as `PixelUniforms.packed` lays out one set: how many they
    are, each set by the order of the indices, and the indices, by which the shader finds its set."""
    size = shader.uniforms.size
    indices = _SLOTS_OFFSET + shader.slots * size
    data = bytearray(indices + -(-shader.slots * _MATERIAL_BYTES // _REGISTER_BYTES) * _REGISTER_BYTES)
    struct.pack_into("<i", data, 0, len(values))
    for slot, material in enumerate(sorted(values)):
        at = _SLOTS_OFFSET + slot * size
        data[at : at + len(values[material])] = values[material]
        struct.pack_into("<i", data, indices + slot * _MATERIAL_BYTES, material)
    return bytes(data)


def image_of_each_texture(shader: GeneratedMaterialShader) -> "dict[str, str]":
    """The value of `shader`'s own that holds the index of each of its textures' images, as
    `scene_render_fragment` takes it: the material of the fragment drawn picks it, so it is
    marked as varying from one fragment to the next."""
    return {
        name: f"NonUniformResourceIndex({name}_image)" for name in shader.textures if name not in ENVIRONMENT_TEXTURES
    }


def values_of(shader: GeneratedMaterialShader, material: "dict[str, Any]") -> "dict[str, object]":
    """The values of `shader`'s `cbuffer` `material`, as `DrawingTextures.preview_surface_materials`
    names it, draws with, by the member each is held in: each input's value, and each texture's
    image, scale, bias, wrap and placement; its heights' are the relief's, read past the image's edges as if
    it repeated."""
    by_input, input_types = shader.members_by_input, SURFACE_MODELS[material["model"]].input_types
    values: "dict[str, object]" = {}

    def put(path: str, value: object) -> None:
        for member in by_input.get(path, ()):
            values[member] = value

    for name, value in material["inputs"].items():
        if name == DISPLACEMENT:
            if RELIEF_HEIGHTS in shader.textures:
                values.update(_values_of_the_relief(value))
            continue
        if not is_textured(value):
            put(f"{SURFACE}/{name}", value[0] if input_types[name] in ("float", "integer") else tuple(value))
            continue
        node = texture_node(name)
        if f"{name}_scaled/in2" in by_input:
            put(f"{name}_scaled/in2", tuple(value["scale"][:3]))
            put(f"{name}_biased/in2", tuple(value["bias"][:3]))
        else:
            put(f"{node}/scale", tuple(value["scale"]))
            put(f"{node}/bias", tuple(value["bias"]))
        put(f"{node}/wrapS", _WRAP_NUMBERS[value["wrap"][0]])
        put(f"{node}/wrapT", _WRAP_NUMBERS[value["wrap"][1]])
        across, up, moved = value.get("placement") or AS_THEY_ARE
        put(f"{name}_across/in2", tuple(across))
        put(f"{name}_up/in2", tuple(up))
        put(f"{name}_moved/in2", tuple(moved))
        for texture in by_input.get(f"{node}/file", ()):
            values[f"{texture}_image"] = int(value["image"])
    return values


def _values_of_the_relief(heights: "dict[str, Any]") -> "dict[str, object]":
    """The values of a relief read from `heights`, a texture as a material's input holds it."""
    channel = "rgba".index("r" if heights["channel"] == "rgb" else heights["channel"])
    # Coordinates that are turned place no height map.
    (across, _), (_, up), moved = heights.get("placement") or AS_THEY_ARE
    return {
        "relief_tiling": (across, up),
        "relief_offset": (-moved[0], -moved[1]),
        "relief_scale": float(heights["scale"][channel]),
        "relief_bias": float(heights["bias"][channel]),
        "relief_channel": tuple(float(each == channel) for each in range(4)),
        f"{RELIEF_HEIGHTS}_image": int(heights["image"]),
    }


def images_of(material: "dict[str, Any]") -> "list[int]":
    """The index of each image `material` reads, in the drawing's images."""
    return [int(value["image"]) for value in material["inputs"].values() if is_textured(value)]


def _transmission_as_coverage(source: str) -> str:
    """`source` with the light passing through the surface taken as how much of what is behind it
    shows, as MaterialX's opacity method for transmission takes it: the transmission reads no
    light, and what it lets through is laid into the surface's transparency."""
    start = source.find("float3 mx_surface_transmission(")
    if start < 0:
        raise MaterialXShaderNotGenerated("the generated shader writes no `mx_surface_transmission`")
    opened = source.index("{", start)
    closed = _matching_brace(source, opened)
    source = source[: opened + 1] + "\n    return tint;\n" + source[closed:]
    section = source.find(_TRANSMISSION_SECTION)
    if section < 0:
        raise MaterialXShaderNotGenerated("the generated shader lays out no light passing through the surface")
    added = re.compile(r"(\w+)\.color \+= (\w+)\.response;")
    match = added.search(source, section)
    if match is None:
        raise MaterialXShaderNotGenerated("the generated shader adds the light passing through the surface otherwise")
    return source[: match.start()] + f"{match.group(1)}.transparency += {match.group(2)}.response;" + source[match.end() :]


def _occlusion_dims_the_dome(source: str, model: SurfaceModel) -> str:
    """`source`, a shader of `model`, with the share of the sky the surface sees, its own occlusion times the ambient
    occlusion at its fragment by the surfaces' `ambient_occlusion_reaching`, in place of
    MaterialX's ambient occlusion map: `DOME_SCATTER_OCCLUSION` dims the dome's light the surface
    scatters by it, and `DOME_REFLECTION_OCCLUSION` the dome's light it reflects."""
    if source.count(_OCCLUSION_LINE) != 1 or source.count(model.occlusion_parameter) != 1:
        raise MaterialXShaderNotGenerated("the generated shader reads its ambient occlusion otherwise")
    renamed = model.occlusion_parameter.replace(_OCCLUSION_PARAMETER, _RENAMED_OCCLUSION_PARAMETER)
    source = source.replace(model.occlusion_parameter, renamed)
    return source.replace(
        _OCCLUSION_LINE,
        "sky_visible = lerp(1.0, saturate(surface_occlusion_input) * ambient_occlusion_reaching("
        "fragment_clip_position, fragment_camera_depth, "
        f"dot({model.scattered}, float3(0.2126, 0.7152, 0.0722))), u_ambOccGain);\n"
        "        dome_suns_let_through *= lerp(1.0, saturate(surface_occlusion_input), u_ambOccGain);\n"
        "        occlusion = 1.0;",
    )


def _colored_by_the_tint(source: str, model: SurfaceModel) -> str:
    """`source`, a shader of `model`, with the surface's own color multiplied by `surface_tint`
    before anything reads it."""
    name = model.color_parameter
    declared = f"void {model.implementation}(float3 {name}, "
    if source.count(declared) != 1:
        raise MaterialXShaderNotGenerated("the generated shader takes the surface's own color otherwise")
    source = source.replace(declared, f"void {model.implementation}(float3 {name}_untinted, ")
    opened = source.index("{", source.index(f"void {model.implementation}(")) + 1
    return f"{source[:opened]}\n    float3 {name} = {name}_untinted * surface_tint;{source[opened:]}"


def _without_what_counts_for_nothing(source: str, model: SurfaceModel) -> str:
    """`source`, a shader of `model`, running each part of the surface only where the light it sends
    back counts. MaterialX's node works out the metal and what is not metal for every light, and
    then multiplies one of them by zero on nearly every surface."""
    for part, counts in model.counts_where.items():
        run = re.compile(rf"^( *)(mx_\w+<\w+>\(closureData, .*, {part}\);)$", re.M)
        source, found = run.subn(rf"\1if ({counts}) \2", source)
        if not found:
            raise MaterialXShaderNotGenerated(f"the generated shader works out no `{part}`")
    return source


def where_the_eye_lies(shader: GeneratedMaterialShader, surfaces: int = 1) -> "tuple[int, ...]":
    """Each byte offset the eye's position lies at in the values `shader` reads: once, or, for a
    shader holding the values of several surfaces as `values_of_a_draw` lays them out, once in the
    set of each of `surfaces` of them. None where the shader reads no eye."""
    member = next((each for each in shader.uniforms.members if each.name == "u_viewPosition"), None)
    if member is None:
        return ()
    if not shader.slots:
        return (member.offset,)
    return tuple(_SLOTS_OFFSET + slot * shader.uniforms.size + member.offset for slot in range(surfaces))


def _values_for_each_slot(source: str, slots: int) -> str:
    """`source` with its `cbuffer`'s values held once for each of `slots` surfaces: the values a
    struct, the `cbuffer` an array of them and the index of each one's material in rising order, and
    each value read from the slot of the material of the fragment drawn, which the entry point keeps.
    An array, such as MaterialX's light list, stays one for every surface."""
    opened = source.index(f"cbuffer {PIXEL_UNIFORM_BUFFER}")
    closed = source.index("}", source.index("{", opened)) + 1
    members = re.findall(r"^\s*uniform\s+(\w+)\s+(\w+)\s*;\s*$", source[opened:closed], re.M)
    arrays = "".join(re.findall(r"^\s*uniform\s+\w+\s+\w+\s*\[[^\]]*\]\s*;\s*\n", source[opened:closed], re.M))
    declared = "".join(f"    {type_name} {name};\n" for type_name, name in members)
    read = "".join(f"#define {name} {READ_FROM_ITS_SLOT}{name}\n" for _type_name, name in members)
    replaced = (
        f"struct PixelValues\n{{\n{declared}}};\n"
        f"cbuffer {PIXEL_UNIFORM_BUFFER}\n{{\n    int surfaces_drawn;\n    PixelValues pixel_values[{slots}];\n"
        f"    int4 materials_drawn[{-(-slots // 4)}];\n{arrays}}}\n"
        "static int drawn_slot;\n"
        "int slot_of_the_material(int material)\n{\n"
        "    int slot = 0;\n"
        "    for (int left = surfaces_drawn; left > 1;)\n    {\n"
        "        int half = left / 2;\n"
        "        int middle = slot + half;\n"
        "        if (materials_drawn[middle / 4][middle % 4] <= material) slot = middle;\n"
        "        left -= half;\n"
        "    }\n"
        "    return slot;\n}\n"
        f"{read}"
    )
    return source[:opened] + replaced + source[closed:]


def _matching_brace(source: str, opened: int) -> int:
    """The index of the `}` closing the `{` at `opened`."""
    depth = 0
    for at in range(opened, len(source)):
        if source[at] == "{":
            depth += 1
        elif source[at] == "}":
            depth -= 1
            if depth == 0:
                return at
    raise MaterialXShaderNotGenerated("the generated shader's braces do not close")
