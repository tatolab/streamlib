# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A MaterialX material's pixel shader, as MaterialX's own Slang generator writes it.

The generator writes the whole shader, BSDFs included. Two of its declarations are changed so the
engine binds it as it binds every shader: each texture, a `SamplerTexture2D` the generator keeps in
its `cbuffer`, becomes a combined `Sampler2D` of its own named as the generator names it, and the
`cbuffer` keeps the values alone, which a draw fills with the bytes `PixelUniforms.packed` lays out.
"""

from __future__ import annotations

import hashlib
import importlib
import re
import struct
from dataclasses import dataclass, field, replace
from functools import cached_property
from pathlib import Path
from collections.abc import Mapping
from typing import Any

from .materialx_textures_left_out import IN_PLACE_OF_A_TEXTURE, stand_in_for, with_stand_ins
from .scene_render_area_lights_reaching import AREA_LIGHTS_REACHING_SLANG, AREA_LIGHTS_TOLD_SLANG
from .scene_render_lights_at_hand import LIGHT_RECORDS_SLANG
from .scene_render_occlusion import SPECULAR_OCCLUSION_SLANG

#: The `cbuffer` the generator keeps a pixel shader's values in.
PIXEL_UNIFORM_BUFFER = "pixelCB"

#: The lights the generator's light loop is written for: any number above none writes the loop,
#: whose lights `scene_render_fragment` reads from the scene's own records in place of
#: MaterialX's light list.
_LIGHT_LOOP_SOURCES = 1

#: How an image is read at a fragment, among those helpers.
IMAGE_READ = """// How many mip levels coarser than its footprint an image is read, below 0 finer.
static float image_level_bias = 0.0;
float4 texture(Sampler2D tex, float2 uv) {
    return THE_TEXTURES_ARE_READ ? tex.SampleBias(uv, image_level_bias) : in_place_of_a_texture;
}"""

#: The texture a relief reads its heights from, by the name its shader binds it under, which a
#: shader with one holds: `materialx_relief`.
RELIEF_HEIGHTS = "relief_heights"

#: The generator's own texture type and the four helpers that read it, in the prelude it writes,
#: which the rewrite replaces with ones over a combined `Sampler2D`.
_COMBINED_SAMPLER_PRELUDE = f"""typealias SamplerTexture2D = Sampler2D;

// Whether the material reads its images, `scene_render_left_out`, and the texel the one read next is
// where it does not: `materialx_textures_left_out`.
static const bool THE_TEXTURES_ARE_READ = true;
static float4 {IN_PLACE_OF_A_TEXTURE} = float4(0.5, 0.5, 1.0, 1.0);

float4 textureLod(Sampler2D tex, float2 uv, float lod) {{
    return THE_TEXTURES_ARE_READ ? tex.SampleLevel(uv, lod) : {IN_PLACE_OF_A_TEXTURE};
}}
{IMAGE_READ}
float4 textureGrad(Sampler2D tex, float2 uv, float2 ddx_, float2 ddy_) {{
    return THE_TEXTURES_ARE_READ ? tex.SampleGrad(uv, ddx_, ddy_) : {IN_PLACE_OF_A_TEXTURE};
}}
int2 textureSize(Sampler2D tex, int mipLevel)
{{
    uint width, height, levels;
    tex.GetDimensions(mipLevel, width, height, levels);
    return int2(int(width), int(height));
}}"""


class MaterialXShaderNotGenerated(Exception):
    """A material MaterialX could not write a shader for, with why."""


@dataclass(frozen=True)
class UniformMember:
    """One value of the pixel `cbuffer`: its name, MaterialX type, std140 offset and value."""

    name: str
    type_name: str
    offset: int
    value: object


@dataclass(frozen=True)
class PixelUniforms:
    """The pixel `cbuffer`'s values laid out as std140 lays them out."""

    members: tuple[UniformMember, ...]
    size: int

    def packed(self, overrides: "dict[str, object] | None" = None) -> bytes:
        """The `cbuffer`'s bytes, each member its value, or the value `overrides` gives it."""
        overrides = overrides or {}
        data = bytearray(self.size)
        for member in self.members:
            value = overrides.get(member.name, member.value)
            if value is None:
                continue
            _pack_into(data, member.offset, member.type_name, value)
        return bytes(data)


@dataclass(frozen=True)
class GeneratedMaterialShader:
    """One material's pixel shader, its textures by the name it binds each under, and its values."""

    pixel_source: str
    vertex_data_struct: str
    textures: "dict[str, str]"
    uniforms: PixelUniforms
    key: str = field(default="")
    #: The `cbuffer` members each input of the document's nodes is held in, by the input's path,
    #: such as `surface/roughness`: one for each node taking the value of a node graph's input.
    members_by_input: "dict[str, tuple[str, ...]]" = field(default_factory=dict)
    #: How many surfaces' values the `cbuffer` holds, each in a slot of its own; 0 for one set of
    #: values, as a document's own material's shader holds.
    slots: int = 0
    #: Whether it leaves the light soaking into the surface apart from the light it returns:
    #: `materialx_soaked_light`.
    soaks: bool = False

    @cached_property
    def _called(self) -> "frozenset[str]":
        """Every function its entry point calls, itself or through another."""
        bodies: "dict[str, str]" = {}
        for name, body in _FUNCTION.findall(self.pixel_source):
            bodies[name] = bodies.get(name, "") + body
        called, to_read = set(), ["fragmentMain"]
        while to_read:
            for name in bodies.keys() & set(re.findall(r"\b(\w+)(?:<\w+>)?\(", bodies.get(to_read.pop(), ""))) - called:
                called.add(name)
                to_read.append(name)
        return frozenset(called)

    @property
    def reflects(self) -> bool:
        """Whether the surface reflects its environment: a diffuse one alone does not."""
        return "mx_environment_radiance" in self._called

    @property
    def lit_by_lights(self) -> bool:
        """Whether the scene's lights light it: one that only glows is as bright without them."""
        return "sampleLightSource" in self._called

    @property
    def unlit(self) -> bool:
        """Whether it is a `surface_unlit`, whose shader the generator writes no lighting into."""
        return not any(name in self.textures for name in ENVIRONMENT_TEXTURES) and _LIGHT_LIST not in self.pixel_source


#: A function of a shader as the generator writes it: its name and its body.
_FUNCTION = re.compile(r"^\w+ (\w+)(?:<[^>]*>)?\([^;{]*\)[^;{]*\n\{\n(.*?)^\}", re.MULTILINE | re.DOTALL)


# std140: the alignment and size of each MaterialX type a `cbuffer` holds.
_LAYOUT = {
    "float": (4, 4),
    "integer": (4, 4),
    "boolean": (4, 4),
    # A name the shader never reads, such as an image's layer, which the generator writes an int.
    "string": (4, 4),
    "vector2": (8, 8),
    "vector3": (16, 12),
    "color3": (16, 12),
    "vector4": (16, 16),
    "color4": (16, 16),
    "matrix33": (16, 48),
    "matrix44": (16, 64),
    # The closures MaterialX declares as uniforms, structs of two float3s and of a float3 and a
    # float.
    "surfaceshader": (16, 32),
    "displacementshader": (16, 16),
}


def _aligned(offset: int, alignment: int) -> int:
    return (offset + alignment - 1) // alignment * alignment


def std140_members(declared: "list[tuple[str, str, object]]") -> PixelUniforms:
    """`declared` `(name, type, value)` members laid out as std140 lays out a `cbuffer`."""
    offset = 0
    members = []
    for name, type_name, value in declared:
        if type_name not in _LAYOUT:
            raise MaterialXShaderNotGenerated(f"uniform `{name}` is a {type_name}, which no layout here holds")
        alignment, size = _LAYOUT[type_name]
        offset = _aligned(offset, alignment)
        members.append(UniformMember(name, type_name, offset, value))
        offset += size
    return PixelUniforms(tuple(members), _aligned(offset, 16))


def _pack_into(data: bytearray, offset: int, type_name: str, value: object) -> None:
    if type_name == "float":
        struct.pack_into("<f", data, offset, float(value))  # type: ignore[arg-type]
    elif type_name in ("integer", "boolean", "string"):
        struct.pack_into("<i", data, offset, int(value))  # type: ignore[arg-type]
    elif type_name in ("vector2", "vector3", "color3", "vector4", "color4"):
        numbers = [float(number) for number in value]  # type: ignore[union-attr]
        struct.pack_into(f"<{len(numbers)}f", data, offset, *numbers)
    elif type_name == "matrix44":
        numbers = [float(number) for number in value]  # type: ignore[union-attr]
        struct.pack_into("<16f", data, offset, *numbers)
    elif type_name == "matrix33":
        numbers = [float(number) for number in value]  # type: ignore[union-attr]
        for row in range(3):
            struct.pack_into("<3f", data, offset + 16 * row, *numbers[3 * row : 3 * row + 3])


#: A function of MaterialX's noises, each of which hands back numbers about 0, as the generator
#: writes it, up to its body.
_NOISE = re.compile(r"^((float[234]?) mx_(?:perlin|cell|fractal2d|fractal3d|worley)_noise_\w+\([^)]*\)\s*\{)", re.M)


def with_noise_that_can_be_left_out(source: str) -> str:
    """`source` whose noises are 0 where the material reads no textures."""
    return _NOISE.sub(r"\1\n    if (!THE_TEXTURES_ARE_READ) return \2(0.0);", source)


def rewritten_for_combined_samplers(source: str) -> tuple[str, list[str]]:
    """`source` with its textures as combined samplers named as the generator names them, out of
    its `cbuffer`, and those names in order."""
    start = source.index("struct SamplerTexture2D")
    last_helper = source.index("int2 textureSize(SamplerTexture2D tex, int mipLevel)")
    end = source.index("}", source.index("{", last_helper)) + 1
    source = source[:start] + _COMBINED_SAMPLER_PRELUDE + source[end:]
    opened = source.index(f"cbuffer {PIXEL_UNIFORM_BUFFER}")
    closed = source.index("}", source.index("{", opened)) + 1
    block = source[opened:closed]
    textures = re.findall(r"^\s*uniform SamplerTexture2D (\w+);\s*$", block, re.M)
    block = re.sub(r"^\s*uniform SamplerTexture2D \w+;\s*\n", "", block, flags=re.M)
    hoisted = "".join(f"Sampler2D {name};\n" for name in textures)
    return source[:opened] + hoisted + "\n" + block + source[closed:], textures


#: A function that answers for one kind of light, reflected, let through, from the surroundings or
#: given off, which its first argument says; where that argument is made; and a function's start.
_LIT_FUNCTION = re.compile(r"^void (\w+)\(ClosureData closureData, ", re.M)
_KIND_OF_LIGHT_MADE = re.compile(r"ClosureData closureData = makeClosureData\((\w+), ")
_FUNCTION_START = re.compile(r"^\w[\w<> ]* \w+(?:<[^>]*>)?\([^;]*$")


def written_for_each_kind_of_light(source: str) -> str:
    """`source` with each function that is handed the kind of light it answers for compiled once
    for each kind it is called with, holding that kind's own branch alone.

    The generator calls each BSDF once for every kind and has it choose by a value the compiler
    doesn't follow, so every call would hold every branch, the scene's lights and shadows in each:
    two thirds of the shader, none of it ever run, and most of the time it takes to build."""
    names = "|".join(_LIT_FUNCTION.findall(source))
    if not names:
        return source
    called = re.compile(rf"\b({names})\(closureData, ")
    source = _LIT_FUNCTION.sub(r"void \1<let KIND_OF_LIGHT : int>(ClosureData closureData, ", source)
    kind, lines = "", []
    for line in source.replace("closureData.closureType", "KIND_OF_LIGHT").split("\n"):
        if made := _KIND_OF_LIGHT_MADE.search(line):
            kind = made[1]
        elif _FUNCTION_START.match(line):
            kind = "KIND_OF_LIGHT" if "<let KIND_OF_LIGHT : int>" in line else ""
        elif called.search(line):
            if not kind:
                raise MaterialXShaderNotGenerated(f"no kind of light is named where the shader calls `{line.strip()}`")
            line = called.sub(rf"\1<{kind}>(closureData, ", line)
        lines.append(line)
    return "\n".join(lines)


def vertex_data_struct(source: str) -> str:
    """The `VertexData` struct the generated pixel shader reads its varyings from."""
    match = re.search(r"struct VertexData\s*\{[^}]*\}", source)
    if match is None:
        raise MaterialXShaderNotGenerated("the generated shader declares no VertexData")
    return match.group(0) + ";"


def the_document_at(document: Path) -> Any:
    """The MaterialX document the file `document` holds, over the standard libraries. Raises
    `MaterialXShaderNotGenerated` where it does not read."""
    mx: Any = importlib.import_module("MaterialX")
    libraries, _search_path = the_standard_libraries(mx)
    doc = mx.createDocument()
    doc.importLibrary(libraries)
    try:
        mx.readFromXmlFile(doc, str(document))
    except Exception as failure:  # MaterialX raises its own kinds, each an Exception
        raise MaterialXShaderNotGenerated(f"{document} does not read: {failure}") from None
    return doc


def generated_shader_of(
    doc: Any,
    named_as: str,
    material_name: "str | None" = None,
    *,
    every_input_a_value: bool = False,
    dimmed_by_occlusion: bool = False,
    see_through: bool = False,
) -> GeneratedMaterialShader:
    """The pixel shader MaterialX's Slang generator writes for `material_name` in the MaterialX
    document `doc`, or its first material, `named_as` naming the document in a refusal. With
    `every_input_a_value`, every input of its nodes is a value of the `cbuffer`, so another
    value draws without another shader; otherwise only the inputs its node definitions' own
    interfaces name are. With `dimmed_by_occlusion`, the shader dims the sky's light by the share of
    it the surface sees. With `see_through`, the shader writes how much of what is behind the
    surface it covers into alpha, and drops a fragment it leaves wholly uncovered."""
    # MaterialX's Python bindings carry no type stubs.
    mx: Any = importlib.import_module("MaterialX")
    mx_gen: Any = importlib.import_module("MaterialX.PyMaterialXGenShader")
    mx_slang: Any = importlib.import_module("MaterialX.PyMaterialXGenSlang")

    libraries, search_path = the_standard_libraries(mx)
    valid, why = doc.validate()
    if not valid:
        raise MaterialXShaderNotGenerated(f"{named_as} is not a valid MaterialX document: {why}")
    materials = doc.getMaterialNodes()
    chosen = [m for m in materials if material_name is None or m.getName() == material_name]
    if not chosen:
        names = ", ".join(m.getName() for m in materials) or "none"
        raise MaterialXShaderNotGenerated(f"{named_as} holds no material `{material_name}`; it holds {names}")
    material = chosen[0]

    generator = mx_slang.SlangShaderGenerator.create()
    context = mx_gen.GenContext(generator)
    context.registerSourceCodeSearchPath(search_path)
    color_management = mx_gen.DefaultColorManagementSystem.create(generator.getTarget())
    color_management.loadLibrary(libraries)
    generator.setColorManagementSystem(color_management)
    options = context.getOptions()
    options.shaderInterfaceType = (
        mx_gen.ShaderInterfaceType.SHADER_INTERFACE_COMPLETE
        if every_input_a_value
        else mx_gen.ShaderInterfaceType.SHADER_INTERFACE_REDUCED
    )
    options.hwSpecularEnvironmentMethod = mx_gen.HwSpecularEnvironmentMethod.SPECULAR_ENVIRONMENT_PREFILTER
    options.hwMaxActiveLightSources = _LIGHT_LOOP_SOURCES
    options.targetColorSpaceOverride = "lin_rec709"
    options.fileTextureVerticalFlip = True
    options.hwTransparency = see_through
    options.hwAmbientOcclusion = dimmed_by_occlusion
    try:
        shader = generator.generate(material.getName(), material, context)
    except Exception as failure:  # MaterialX raises its own kinds, each an Exception
        raise MaterialXShaderNotGenerated(
            f"MaterialX could not write a shader for `{material.getName()}`: {failure}"
        ) from None
    pixel = shader.getStage(mx_gen.PIXEL_STAGE)
    source = shader.getSourceCode(mx_gen.PIXEL_STAGE)
    rewritten, texture_names = rewritten_for_combined_samplers(source)
    rewritten = with_noise_that_can_be_left_out(written_for_each_kind_of_light(rewritten))

    textures: "dict[str, str]" = {}
    stand_ins: "dict[str, str]" = {}
    declared = []
    members_by_input: "dict[str, tuple[str, ...]]" = {}
    for block in pixel.getUniformBlocks().values():
        if block.getName() == "LightData":
            continue
        for index in range(block.size()):
            port = block[index]
            name, type_name = port.getVariable(), port.getType().getName()
            value = port.getValue().getData() if port.getValue() is not None else None
            if port.getPath():
                members_by_input[port.getPath()] = (*members_by_input.get(port.getPath(), ()), name)
            if type_name == "filename":
                textures[name] = str(value) if value is not None else ""
                if name not in ENVIRONMENT_TEXTURES:
                    stand_ins[name] = stand_in_for(doc, port.getPath())
                continue
            declared.append((name, type_name, _number_value(value)))
    missing = [name for name in texture_names if name not in textures]
    if missing:
        raise MaterialXShaderNotGenerated(f"the shader reads textures MaterialX names no file for: {missing}")
    rewritten = with_stand_ins(rewritten, stand_ins)
    key = hashlib.sha256((mx.getVersionString() + rewritten).encode()).hexdigest()
    return GeneratedMaterialShader(
        rewritten, vertex_data_struct(source), textures, std140_members(declared), key, members_by_input
    )


def with_its_images_values(shader: GeneratedMaterialShader) -> GeneratedMaterialShader:
    """`shader` with the index of the drawing's image each of its own textures is read from held
    in a value of its `cbuffer`, `{texture}_image`, so another image draws without another
    shader."""
    names = [name for name in shader.textures if name not in ENVIRONMENT_TEXTURES]
    source = shader.pixel_source
    opened = source.index(f"cbuffer {PIXEL_UNIFORM_BUFFER}")
    closed = source.index("}", source.index("{", opened))
    added = "".join(f"    uniform int {name}_image;\n" for name in names)
    members = [(member.name, member.type_name, member.value) for member in shader.uniforms.members]
    members += [(f"{name}_image", "integer", 0) for name in names]
    return replace(shader, pixel_source=source[:closed] + added + source[closed:], uniforms=std140_members(members))


#: MaterialX's standard libraries and their search path, loaded the first time a shader is generated.
_STANDARD_LIBRARIES: "tuple[Any, Any] | None" = None


def the_standard_libraries(mx: Any) -> "tuple[Any, Any]":
    """MaterialX's standard libraries and their search path, loaded once: loading them takes
    longer than generating a shader."""
    global _STANDARD_LIBRARIES
    if _STANDARD_LIBRARIES is None:
        libraries = mx.createDocument()
        search_path = mx.getDefaultDataSearchPath()
        mx.loadLibraries(mx.getDefaultDataLibraryFolders(), search_path, libraries)
        _STANDARD_LIBRARIES = (libraries, search_path)
    return _STANDARD_LIBRARIES


def _number_value(value: object) -> object:
    """A MaterialX value as numbers: a vector or matrix as its sequence, a bool or number as is,
    and a number written out, such as a geometric property's index, as that number."""
    if value is None or isinstance(value, (bool, int, float)):
        return value
    if isinstance(value, str):
        try:
            return int(value)
        except ValueError:
            return None
    if hasattr(value, "asTuple"):
        return value.asTuple()  # type: ignore[attr-defined]
    try:
        return tuple(value)  # type: ignore[arg-type]
    except TypeError:
        return None


#: The two images MaterialX lights a surface from, which Scene Render's own prefiltered cubes take
#: the place of.
ENVIRONMENT_TEXTURES = ("u_envRadiance", "u_envIrradiance")

#: The calls MaterialX's prefiltered environment lighting reads its two images with, as its
#: generator writes them.
_RADIANCE_LOOKUP = "mx_latlong_map_lookup(L, u_envMatrix, mx_latlong_alpha_to_lod(avgAlpha), u_envRadiance)"
_IRRADIANCE_LOOKUP = "mx_latlong_map_lookup(N, u_envMatrix, 0.0, u_envIrradiance)"
#: Where that lighting hands back the light a surface reflects, and the light it scatters, dimmed or
#: not by the share of the sky the surface sees.
_RADIANCE_RETURNED = "    return Li * FG * u_envLightIntensity;\n}"
_IRRADIANCE_RETURNED = re.compile(r"    return (Li \* u_envLightIntensity(?: \* sky_visible)?);\n\}")


#: What MaterialX's closures hand on, and how its entry point starts each one off.
_CLOSURE = "struct BSDF { float3 response; float3 throughput; };"
_NO_CLOSURE = "BSDF(float3(0.0),float3(1.0))"
#: Where a lobe takes the light around it that it reflects, by its alpha, or scatters.
_ENVIRONMENT_TAKEN = re.compile(
    r"float3 Li = mx_environment_(?:radiance\(N, V, X, (\w+), \w+, fd\)|irradiance\(N\)(?: \*([^;]*))?);\n"
    r"(?:[^\n}]*\n)*?( *)bsdf\.response = Li \*([^;]*);\n"
)
#: Where MaterialX weighs the light around that a lobe reflects by how much its surface reflects of it.
_ENVIRONMENT_WEIGHED = "    return Li * FG * u_envLightIntensity"
#: Where closures are added, layered, mixed and dimmed, each in proportion to what they respond with.
_CLOSURES_JOINED = re.compile(r"( *)result\.response = ([^;]*in1\.response[^;]*|[^;]*top\.response[^;]*|[^;]*fg\.response[^;]*);\n")
#: Where a surface gives what its closures send of the light around it to the eye.
_ENVIRONMENT_GIVEN = re.compile(r"( *)\w+\.color \+= occlusion \* (\w+)\.response;\n")
#: Where a surface gives light no lamp or surrounding shines on it: what it glows with, and what passes through it.
_ITS_OWN_GIVEN = re.compile(r"( *)\w+\.color \+= (?!occlusion \*|lightShader\.intensity \*)([^;]*);\n")
_GLOWS = "makeClosureData(CLOSURE_TYPE_EMISSION,"


#: What the surface shader adds up of the light around the fragment that it mirrors to the eye, as far as
#: its surface is smooth enough to show the scene in it, and how much of all the light leaving it that is.
#: The same again were all of it lit by 1 from all around, and all the surface would send of that.
_MIRRORED_SLANG = """static float3 mirrored_light = float3(0.0, 0.0, 0.0);
static float3 mirrored_of_even_light = float3(0.0, 0.0, 0.0);
static float3 sent_of_even_light = float3(0.0, 0.0, 0.0);
// What it glows with and what passes through it, which no light shining on it makes more or less.
static float3 its_own_light = float3(0.0, 0.0, 0.0);
// How much of its light it mirrors, of what shines on it and were that even all around; the larger counts.
static float mirrored_of_its_light = 0.0;
static float mirrored_were_it_even = 0.0;
static float mirrored_share = 0.0;
// How much of the light around the last lobe asking for it reflects.
static float3 last_reflects = float3(0.0, 0.0, 0.0);
"""


def telling_what_it_mirrors(source: str) -> str:
    """`source`, a stage `scene_render_fragment` wrote, leaving how much of its light is mirrored in
    `mirrored_share`: each of its closures carries beside what it responds with how much of that is
    mirrored by a surface smooth enough to show the scene, weighed and hidden by the layers over it as
    the rest is, and both again as they would be in even light.

    The share is the larger of the two: that of its light, so a bright sign counts on a surface that
    mirrors little, and that in even light, so what is dark in a mirror counts as what is bright in it,
    of as much of its light as is not its own, so a neon tube of dark glass does not count as a mirror."""
    if _CLOSURE not in source:
        return _MIRRORED_SLANG + source
    source = source.replace(_CLOSURE, _CLOSURE.replace(" };", " float3 mirrored; float3 even_mirrored; float3 even; };"))
    source = source.replace(_NO_CLOSURE, "BSDF(float3(0.0),float3(1.0),float3(0.0),float3(0.0),float3(0.0))")
    lobes = len(re.findall(r"float3 Li = mx_environment_(?:ir)?radiance\(", source))

    def telling(taken: "re.Match[str]") -> str:
        alpha, scattered, indent, sent = taken.groups()
        if alpha is None:
            return f"{taken[0]}{indent}bsdf.even = {f'({scattered.strip()}) * ' if scattered else ''}{sent.strip()};\n"
        told = f"{taken[0]}{indent}bsdf.even = last_reflects * {sent.strip()};\n"
        shown = f"share_shown_by(sqrt(mx_average_alpha({alpha})))"
        return f"{told}{indent}bsdf.mirrored = bsdf.response * {shown};\n{indent}bsdf.even_mirrored = bsdf.even * {shown};\n"

    source, told = _ENVIRONMENT_TAKEN.subn(telling, source)
    source = _CLOSURES_JOINED.sub(
        lambda joined: joined[0]
        + "".join(
            f"{joined[1]}result.{member} = {joined[2].replace('.response', f'.{member}')};\n"
            for member in ("mirrored", "even_mirrored", "even")
        ),
        source,
    )
    source, given = _ENVIRONMENT_GIVEN.subn(
        r"\g<0>\1mirrored_light += occlusion * \2.mirrored;\n"
        r"\1mirrored_of_even_light += \2.even_mirrored;\n\1sent_of_even_light += \2.even;\n",
        source,
    )
    source, its_own = _ITS_OWN_GIVEN.subn(r"\g<0>\1its_own_light += \2;\n", source)
    weighed = source.count(_ENVIRONMENT_WEIGHED)
    source = source.replace(_ENVIRONMENT_WEIGHED, f"    last_reflects = FG;\n{_ENVIRONMENT_WEIGHED}")
    if told != lobes or (lobes and not (given and weighed)) or its_own < source.count(_GLOWS):
        raise MaterialXShaderNotGenerated("the generated shader reflects its environment otherwise than Scene Render expects")
    light, returned, rest = source.rpartition("    return float4(min(")
    return f"{_MIRRORED_SLANG}{light}{_MIRRORED_SHARE_SLANG}{returned}{rest}"


#: How much of the light an entry point returns is mirrored, before its surface's tint.
_MIRRORED_SHARE_SLANG = """    const float3 seen_as = float3(0.2126, 0.7152, 0.0722);
    float all_its_light = max(dot(out1.rgb, seen_as), 1e-6);
    mirrored_of_its_light = dot(mirrored_light, seen_as) / all_its_light;
    mirrored_were_it_even = dot(mirrored_of_even_light, seen_as) / max(dot(sent_of_even_light, seen_as), 1e-6)
                          * saturate(1.0 - dot(its_own_light, seen_as) / all_its_light);
    mirrored_share = saturate(max(mirrored_of_its_light, mirrored_were_it_even));
"""


#: The light the scene's dome lights send, read from `LIGHT_RECORDS_SLANG` and from the prefiltered cube each
#: read is handed: from the image of one that has one, and as much from every way from one that
#: has none, or in a scene without lights, which is lit softly all around. What blocks the sky dims
#: it, `occlusion` the share it lets through.
DOME_READ_SLANG = """
// Whether what surrounds a surface lights it, the dome and the scene's other surfaces:
// `scene_render_left_out`.
static const bool THE_SURROUNDINGS_LIGHT = true;

THE_SPECULAR_OCCLUSION
float3 domes_reflected(SamplerCube prefiltered, float3 way, float level, float occlusion) {
    if (!THE_SURROUNDINGS_LIGHT) return float3(0.0, 0.0, 0.0);
    float3 light = from_every_way.rgb * occlusion;
    float3 radiance = from_the_domes_images.rgb;
    if (any(radiance > 0.0)) light += radiance * dome_reflection_reaching(prefiltered, way, level, occlusion);
    return light;
}

float3 domes_scattered(SamplerCube irradiance, float3 n, float occlusion) {
    if (!THE_SURROUNDINGS_LIGHT) return float3(0.0, 0.0, 0.0);
    float3 light = from_every_way.rgb * occlusion;
    float3 radiance = from_the_domes_images.rgb;
    if (any(radiance > 0.0)) light += radiance * dome_irradiance_reaching(irradiance, n, occlusion);
    return light;
}
""".replace("THE_SPECULAR_OCCLUSION\n", SPECULAR_OCCLUSION_SLANG)

#: What an entry point reads of its fragment past MaterialX's source.
_MATERIAL_OF_SLANG = """
// The drawing's index of the material `fragment`'s mesh is bound to, read before MaterialX's
// source makes `material` a macro.
int material_of(VertexToFragment fragment) {
    return fragment.material;
}
"""

#: The scene's light the reflections found at the fragment, which its entry point
#: reads, and the reflected light of the dome giving way to it by the share found.
_SCENE_REFLECTED_SLANG = """
static float4 scene_reflection;
// The light the scene's surfaces bounce onto the fragment, which its surface scatters beside the
// dome's.
static float4 scene_bounced_light;
// The light of the scene's glowing objects the fragment reflects to the eye.
static float3 scene_glow_shine;

// `dome`, the dome's light around the reflected direction, and the light of the glowing objects
// there, with the scene's own light the reflections found in their place by their share and what a reflection of `roughness` shows of it; the dome's alone for light bent through the
// surface, which the reflections do not trace.
float3 scene_reflected_over(bool refraction, float3 dome, float roughness) {
    return refraction ? dome : lerp(dome + scene_glow_shine, scene_reflection.rgb, scene_reflection.a * share_shown_by(roughness));
}
"""

#: The light list the generator's light loop reads from its `cbuffer`, and its count of the lights
#: in it, which `_SCENE_LIGHTS_SLANG` takes the place of.
_LIGHT_LIST = "    uniform LightData u_lightData[MAX_LIGHT_SOURCES];\n"
_LIGHT_COUNT = "int numActiveLightSources()\n{\n    return min(u_numActiveLightSources, MAX_LIGHT_SOURCES) ;\n}\n"
#: The light loop's read of each light, as the generator writes it.
_LIGHT_SAMPLE = re.compile(r"sampleLightSource\(u_lightData\[activeLightIndex\], (\w+)\.positionWorld, lightShader\);")

#: The light one of the scene's lights sends to a point, as MaterialX's light loop reads it, from
#: what `Records::texel(light, texel)` reads of the light's record and in the shadow `shadow_reaching`
#: reads. `lightshader` and `M_PI` are MaterialX's; its source makes `material` a macro by here.
SCENE_LIGHT_SLANG = """// The light the scene's light `index` sends to `position`, whose surface's own normal is
// `surface_normal`, seen from `eye`, each in its shadow: a distant light along its facing; a
// sphere light falling off with its distance squared from its center; a spot faded over its
// cone's softness. A dome, and a rect or disk light, which shines from
// no one direction, send nothing here: they light through the environment. Nor does a light
// wholly behind the side of the surface the eye sees, a sphere's whole ball included, which is
// never read in its shadow; a sphere whose center is under the horizon and whose ball rises above
// it lights from its top.
void scene_light<Records : LightRecords>(int index, float3 position, float3 surface_normal, float3 eye, out lightshader result)
{
    result.intensity = float3(0.0, 0.0, 0.0);
    result.direction = float3(0.0, 0.0, 0.0);
    uint light = uint(index);
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    if (kind_intensity_cone_size.x > 1.5) return;
    float3 n = dot(surface_normal, eye - position) < 0.0 ? -surface_normal : surface_normal;
    float3 radiance = Records::texel(light, 1u).rgb * kind_intensity_cone_size.y;
    float4 position_and_softness = Records::texel(light, 2u);
    float3 center = position_and_softness.xyz;
    float3 facing = Records::texel(light, 3u).xyz;
    float3 l = -facing;
    float3 from = l;
    if (kind_intensity_cone_size.x > 0.5) {
        float3 to_light = center - position;
        float distance_squared = max(dot(to_light, to_light), 1e-6);
        l = to_light * rsqrt(distance_squared);
        from = l;
        radiance /= distance_squared;
        if (kind_intensity_cone_size.z > -1.5) {
            float fade = max((1.0 - kind_intensity_cone_size.z) * position_and_softness.w, 1e-4);
            radiance *= smoothstep(kind_intensity_cone_size.z, kind_intensity_cone_size.z + fade, dot(-l, facing));
        }
    }
    if (kind_intensity_cone_size.x < 0.5 && dot(n, l) <= 0.0) return;
    if (kind_intensity_cone_size.x > 0.5) {
        float above = dot(n, center - position);
        if (above <= -kind_intensity_cone_size.w) return;
        // A ball whose center is under the horizon lights from the top of what rises above it.
        if (above < 0.0) from = normalize(center + n * kind_intensity_cone_size.w - position);
    }
    if (any(radiance > 0.0)) {
        radiance *= shadow_reaching(light, position, surface_normal, l, center);
    }
    result.intensity = radiance;
    result.direction = from;
}
"""

#: The scene's lights as a loop over them reads them: `SCENE_LIGHT_SLANG` over the records the
#: scene's passes read, of those at hand the ones that shine from a point or from far off, as the rest
#: send nothing here, every one past those, and in a scene without lights the one a viewer opens a
#: model with, from above the camera. Each loop starts at its first light and takes them in turn.
SCENE_LIGHTS_SLANG = (
    SCENE_LIGHT_SLANG
    + """
// The lights at hand that shine from a point, or from far off along one way, the loop has yet to take.
static uint2 yet_to_shine;

int numActiveLightSources()
{
    if (!THE_LIGHTS_LIGHT) return 0;
    if (view.light_count == 0u) return 1;
    yet_to_shine = uint2(shining_from_a_point_0, shining_from_a_point_1);
    int past = LIGHTS_PAST_THOSE_AT_HAND ? max(int(view.light_count) - int(MOST_LIGHTS_AT_HAND), 0) : 0;
    return countbits(yet_to_shine.x) + countbits(yet_to_shine.y) + past;
}

void light_reaching(int index, float3 position, float3 surface_normal, float3 eye, out lightshader result)
{
    if (view.light_count > 0u) {
        [branch]
        if (!LIGHTS_PAST_THOSE_AT_HAND || any(yet_to_shine != 0u)) {
            uint light;
            if (yet_to_shine.x != 0u) {
                light = firstbitlow(yet_to_shine.x);
                yet_to_shine.x &= yet_to_shine.x - 1u;
            } else {
                light = 32u + firstbitlow(yet_to_shine.y);
                yet_to_shine.y &= yet_to_shine.y - 1u;
            }
            scene_light<LightsAtHand>(light, position, surface_normal, eye, result);
        } else {
            uint before = countbits(shining_from_a_point_0) + countbits(shining_from_a_point_1);
            scene_light<LightsInTheTexture>(MOST_LIGHTS_AT_HAND + index - before, position, surface_normal, eye, result);
        }
        return;
    }
    float3 up = (view.flags & FLAG_Z_UP) != 0u ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0);
    result.direction = normalize(-view.forward + up * 0.6);
    result.intensity = float3(2.4, 2.4, 2.4);
}
"""
)


#: What each field of MaterialX's `VertexData` is, in the surfaces' own `VertexToFragment`.
_VERTEX_DATA_FROM_THE_COLOR_PASS = {
    "SV_Position": "fragment.clip_position",
    "positionWorld": "fragment.world_position",
    "normalWorld": "fragment.world_normal",
    "tangentWorld": "fragment.world_tangent.xyz",
    "bitangentWorld": "cross(fragment.world_normal, fragment.world_tangent.xyz) * fragment.world_tangent.w",
    "texcoord_0": "fragment.texture_coordinates",
}


#: The surface's coordinates where a relief is what the eye sees of it.
_TEXCOORD_UNDER_A_RELIEF = (
    "relief_reaching(fragment.texture_coordinates, fragment.world_position, "
    "normalize(fragment.world_normal), towards_the_eye(fragment), fragment.displaced)"
)

#: Where the light of a scene's light, and the share of a dome's sun its shadow leaves, are dimmed
#: by the shadows a relief casts on itself, and how.
_LIGHT_IN_ITS_SHADOW = "radiance *= shadow_reaching(light, position, surface_normal, l, center);"
_SUN_IN_ITS_SHADOW = "towards, dome_lit_point);"
_FACE_IN_ITS_SHADOW = ": shadow_reaching(light, lit_position, lit_surface_normal, l, Records::texel(light, 2u).xyz);"


@dataclass(frozen=True)
class SceneRenderBindings:
    """Where a Scene Render's color pass binds what a MaterialX material's pixel shader reads
    beyond what its shared prelude declares: the images array the prelude declares, its two
    prefiltered environment cubes, its shadows' Slang, which declares the shadow views and atlases
    at the pass's own bindings and reads them in `shadow_reaching`, its dome's suns' Slang, which declares their cubes at the pass's
    own bindings and reads the dome's cubes in the suns' shadows, its rect and disk lights' Slang,
    which declares their table at the pass's own binding, its reflections' Slang, which
    declares the scene's reflections at the pass's own bindings and reads them in
    `scene_reflection_reaching` and `share_shown_by`, and the slot the material's own values go in, after every binding
    the pass's vertex stage takes; and the brightest light the pass keeps."""

    images: str
    specular: str
    specular_binding: int
    specular_levels: int
    irradiance: str
    irradiance_binding: int
    shadow_read: str
    dome_suns_read: str
    area_lights_read: str
    reflections_read: str
    uniforms_binding: int
    brightest: float


def _followed_by(source: str, statement: str, added: str) -> str:
    """`source` with `added` after its one `statement`."""
    if source.count(statement) != 1:
        raise MaterialXShaderNotGenerated(f"the light a relief shadows is read otherwise than expected: no `{statement}`")
    return source.replace(statement, statement + added)


def _names(source: str, name: str) -> bool:
    """Whether `source` names `name`, as a word of its own. The pattern is tried only where the
    text holds it at all: it takes over a millisecond of a frame to find nothing."""
    return name in source and re.search(rf"\b{name}\b", source) is not None


#: What the entry point of a lit surface's shader reads of the scene's light at its fragment.
_LIGHT_REACHES_THE_FRAGMENT = """    scene_reflection = scene_bounced_light = float4(0.0, 0.0, 0.0, 0.0);
    scene_glow_shine = float3(0.0, 0.0, 0.0);
    if (THE_SURROUNDINGS_LIGHT) {
        scene_reflection = scene_reflection_reaching(fragment.clip_position, fragment.camera_depth);
        scene_bounced_light = bounced_light_reaching(fragment.clip_position, fragment.camera_depth);
        scene_glow_shine = glow_shine_reaching(fragment.clip_position, fragment.camera_depth);
    }
    dome_light_reaches(fragment.world_position, normalize(fragment.world_normal), fragment.clip_position.xy);
    area_lights_reach(fragment.world_position, normalize(fragment.world_normal));
    reflections_found = scene_reflection.a;
    traced_shadows_reach(fragment.clip_position, fragment.camera_depth);
"""


def _lit_by_the_scene(
    source: str,
    shader: GeneratedMaterialShader,
    bindings: SceneRenderBindings,
    dome_reflection_occlusion: str,
    dome_scatter_occlusion: str,
) -> "tuple[str, str]":
    """`source`, `shader`'s pixel shader, lit by the scene as `scene_render_fragment` says, and the
    Slang declaring the light it reads."""
    level = f"{bindings.specular_levels - 1}.0 * sqrt(avgAlpha) * (2.0 - sqrt(avgAlpha))"
    for lookup, read in (
        (
            _RADIANCE_LOOKUP,
            f"scene_reflected_over(fd.refraction, domes_reflected({bindings.specular}, L, {level}, {dome_reflection_occlusion}), sqrt(avgAlpha))",
        ),
        (_IRRADIANCE_LOOKUP, f"domes_scattered({bindings.irradiance}, N, min({dome_scatter_occlusion}, scene_bounced_light.a))"),
    ):
        if source.count(lookup) != 1:
            raise MaterialXShaderNotGenerated(
                f"the generated shader reads its environment otherwise than Scene Render expects: no `{lookup}`"
            )
        source = source.replace(lookup, read)
    if source.count(_LIGHT_LIST) != 1 or source.count(_LIGHT_COUNT) != 1:
        raise MaterialXShaderNotGenerated("the generated shader reads its lights otherwise than Scene Render expects")
    source = source.replace(_LIGHT_LIST, "").replace(_LIGHT_COUNT, SCENE_LIGHTS_SLANG)
    dome_suns_read, area_lights_reaching = bindings.dome_suns_read, AREA_LIGHTS_REACHING_SLANG
    if RELIEF_HEIGHTS in shader.textures:
        source = _followed_by(source, _LIGHT_IN_ITS_SHADOW, " if (THE_LIGHTS_CAST_SHADOWS) radiance *= relief_shadow(l);")
        dome_suns_read = _followed_by(dome_suns_read, _SUN_IN_ITS_SHADOW, " if (THE_LIGHTS_CAST_SHADOWS) dome_suns_lit[sun] *= relief_shadow(towards);")
        area_lights_reaching = _followed_by(area_lights_reaching, _FACE_IN_ITS_SHADOW, " if (THE_LIGHTS_CAST_SHADOWS) left *= relief_shadow(l);")
        area_lights_reaching = area_lights_reaching.replace("SHADOWS_ITSELF = false", "SHADOWS_ITSELF = true")
    source = _LIGHT_SAMPLE.sub(
        r"light_reaching(activeLightIndex, \1.positionWorld, normalize(\1.normalWorld), u_viewPosition, lightShader);\n"
        "            if (all(lightShader.intensity <= 0.0)) continue;",
        source,
    )
    if _names(source, "u_lightData"):
        raise MaterialXShaderNotGenerated("the generated shader reads its lights otherwise than Scene Render expects")
    source, scattered = _IRRADIANCE_RETURNED.subn(
        r"    return max(\1 + scene_bounced_light.rgb, 0.0) + area_lights_reaching(N, N, -1.0);\n}", source
    )
    if scattered != 1 or source.count(_RADIANCE_RETURNED) != 1:
        raise MaterialXShaderNotGenerated("the generated shader hands back its environment's light otherwise than Scene Render expects")
    source = source.replace(
        _RADIANCE_RETURNED,
        "    float3 from_the_faces = float3(0.0, 0.0, 0.0);\n"
        "    if (!fd.refraction) from_the_faces = area_lights_reaching(N, V, sqrt(avgAlpha)) * FG;\n"
        "    return Li * FG * u_envLightIntensity + from_the_faces;\n}",
    )
    left = [name for name in ENVIRONMENT_TEXTURES if _names(source, name)]
    if left:
        raise MaterialXShaderNotGenerated(f"the generated shader still reads {left} somewhere Scene Render does not bind")
    return source, (
        f"[[vk::binding({bindings.specular_binding}, 0)]] SamplerCube {bindings.specular};\n"
        f"[[vk::binding({bindings.irradiance_binding}, 0)]] SamplerCube {bindings.irradiance};\n"
        f"{bindings.shadow_read}\n"
        f"{dome_suns_read}\n"
        f"{bindings.area_lights_read}\n"
        f"{area_lights_reaching}\n"
        f"{bindings.reflections_read}\n"
        f"{_SCENE_REFLECTED_SLANG}\n"
        f"{LIGHT_RECORDS_SLANG}\n"
        f"{DOME_READ_SLANG}\n"
    )


#: How much of the dome's reflected light a surface that reads no occlusion of its own takes: what the
#: surfaces around it leave, but where the traced reflections show, which find what is in the way.
DOME_REFLECTION_LEFT_BY_THE_BOUNCE = (
    "lerp(specular_occlusion(NdotV, scene_bounced_light.a, avgAlpha), 1.0, share_shown_by(sqrt(avgAlpha)))"
)


def scene_render_fragment(
    shader: GeneratedMaterialShader,
    image_of_texture: "Mapping[str, int | str]",
    prelude: str,
    bindings: SceneRenderBindings,
    declarations: str = "",
    entry_lines: str = "",
    dome_reflection_occlusion: str = DOME_REFLECTION_LEFT_BY_THE_BOUNCE,
    dome_scatter_occlusion: str = "1.0",
    tint: "str | None" = None,
    second_coordinates: "str | None" = None,
) -> str:
    """`shader`'s pixel shader as a Scene Render fragment stage after the color pass's shared
    `prelude` and `declarations`: each texture read from the drawing's images at the index
    `image_of_texture` gives it, a number or a value of the shader's own, the environment read
    from Scene Render's prefiltered cubes in place of MaterialX's two images and lit by the dome
    light's radiance, the dome's reflected light dimmed by `dome_reflection_occlusion`, Slang in
    the terms of MaterialX's prefiltered reflection, and the light it scatters by
    `dome_scatter_occlusion` and by what the surfaces bouncing light onto it fill of the
    hemisphere, the light of the dome's suns by their shadows instead, and
    the reflected light giving way to the scene's own, left whole,
    by the share the scene's reflections found at the fragment, the
    light loop reading the scene's lights and their shadows in place
    of MaterialX's light list, and an entry point taking the prelude's `VertexToFragment` that
    drops what the color pass drops, runs `entry_lines` and keeps
    light below the brightest the pass keeps, colored by `tint`, Slang of the fragment, where it is given.
    A second set of texture coordinates is read from `second_coordinates`, Slang of the fragment, where
    the drawing lays one out for it.
    An unlit surface's shader reads none of the scene's light. Raises `MaterialXShaderNotGenerated` where the
    generator wrote its environment lighting, its light loop or its entry point otherwise than
    this expects."""
    source = shader.pixel_source
    for name in ENVIRONMENT_TEXTURES:
        source = source.replace(f"Sampler2D {name};\n", "", 1)
    for name in shader.textures:
        if name in ENVIRONMENT_TEXTURES:
            continue
        if name not in image_of_texture:
            raise MaterialXShaderNotGenerated(f"the drawing holds no image for the texture `{name}`")
        source = source.replace(
            f"Sampler2D {name};\n", f"#define {name} {bindings.images}[{image_of_texture[name]}]\n", 1
        )
    lights_read = light_reaches = lights_told = ""
    if not shader.unlit:
        source, lights_read = _lit_by_the_scene(source, shader, bindings, dome_reflection_occlusion, dome_scatter_occlusion)
        light_reaches, lights_told = _LIGHT_REACHES_THE_FRAGMENT, AREA_LIGHTS_TOLD_SLANG
    source = source.replace(
        f"cbuffer {PIXEL_UNIFORM_BUFFER}", f"[[vk::binding({bindings.uniforms_binding}, 0)]] cbuffer {PIXEL_UNIFORM_BUFFER}", 1
    )
    # The prelude comes first: MaterialX's source defines `material` as a macro.
    declared = (
        f"{prelude}\n"
        f"{lights_read}"
        f"{_MATERIAL_OF_SLANG}\n"
        f"{declarations}\n"
    )
    fields = re.findall(r"\b(\w+)\s*:\s*\w+\s*;", shader.vertex_data_struct)
    handed_on = _VERTEX_DATA_FROM_THE_COLOR_PASS
    if second_coordinates is not None:
        handed_on = {**handed_on, "texcoord_1": second_coordinates}
    if RELIEF_HEIGHTS in shader.textures:
        handed_on = {**handed_on, "texcoord_0": _TEXCOORD_UNDER_A_RELIEF}
    unfilled = [field for field in fields if field not in handed_on]
    if unfilled:
        raise MaterialXShaderNotGenerated(f"the shader reads {unfilled} from its vertex, which Scene Render does not hand on")
    filled = "".join(f"    _vd.{field} = {handed_on[field]};\n" for field in fields)
    # The generator's entry point takes the color pass's struct in place of its own, filling its
    # own from it: slangc cannot call the generator's entry point from another.
    entry = "float4 fragmentMain(VertexData _vd) : SV_Target\n{\n"
    if source.count(entry) != 1:
        raise MaterialXShaderNotGenerated("the generated shader's entry point is not `fragmentMain(VertexData _vd)`")
    source = source.replace(
        entry,
        "float4 main(VertexToFragment fragment) : SV_Target\n{\n"
        # What a cut-out's opacity image is read with.
        + "    take_the_texture_coordinates(fragment, drawn_share());\n"
        + "    image_level_bias = log2(drawn_share());\n"
        + "    discard_what_is_not_drawn(fragment);\n"
        + light_reaches
        + entry_lines
        + f"    VertexData _vd;\n{filled}",
        1,
    )
    returned = "    return out1;\n}"
    if not source.rstrip().endswith(returned):
        raise MaterialXShaderNotGenerated("the generated shader's entry point does not end returning `out1`")
    light = "out1.rgb" if tint is None else f"out1.rgb * {tint}"
    source = source.rstrip()[: -len(returned)] + f"{lights_told}    return float4(min({light}, {bindings.brightest!r}), out1.a);\n}}\n"
    return declared + source
