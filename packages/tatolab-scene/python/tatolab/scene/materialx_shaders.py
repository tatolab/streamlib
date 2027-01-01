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

from .scene_render_lights_at_hand import LIGHT_RECORDS_SLANG
from .scene_render_reflections import ROUGHNESS_FADED_BY, ROUGHNESS_FADING_FROM
from .scene_render_shadows import SHADOW_VIEWS_BINDING
from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG

#: The `cbuffer` the generator keeps a pixel shader's values in.
PIXEL_UNIFORM_BUFFER = "pixelCB"

#: The lights the generator's light loop is written for: any number above none writes the loop,
#: whose lights `scene_render_fragment` reads from the scene's own records in place of
#: MaterialX's light list.
_LIGHT_LOOP_SOURCES = 1

#: How an image is read at a fragment, among those helpers.
IMAGE_READ = """// How many mip levels coarser than its footprint an image is read, below 0 finer.
static float image_level_bias = 0.0;
float4 texture(Sampler2D tex, float2 uv) { return tex.SampleBias(uv, image_level_bias); }"""

#: The texture a relief reads its heights from, by the name its shader binds it under, which a
#: shader with one holds: `materialx_relief`.
RELIEF_HEIGHTS = "relief_heights"

#: The generator's own texture type and the four helpers that read it, in the prelude it writes,
#: which the rewrite replaces with ones over a combined `Sampler2D`.
_COMBINED_SAMPLER_PRELUDE = f"""typealias SamplerTexture2D = Sampler2D;

float4 textureLod(Sampler2D tex, float2 uv, float lod) {{ return tex.SampleLevel(uv, lod); }}
{IMAGE_READ}
float4 textureGrad(Sampler2D tex, float2 uv, float2 ddx_, float2 ddy_) {{ return tex.SampleGrad(uv, ddx_, ddy_); }}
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
    rewritten = written_for_each_kind_of_light(rewritten)

    textures: "dict[str, str]" = {}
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
                continue
            declared.append((name, type_name, _number_value(value)))
    missing = [name for name in texture_names if name not in textures]
    if missing:
        raise MaterialXShaderNotGenerated(f"the shader reads textures MaterialX names no file for: {missing}")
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
_IRRADIANCE_RETURNED = re.compile(r"(    return Li \* u_envLightIntensity(?: \* sky_visible)?);\n\}")


#: The light the scene's dome lights send, read from `LIGHT_RECORDS_SLANG` and from the prefiltered cube each
#: read is handed: from the image of one that has one, and as much from every way from one that
#: has none, or in a scene without lights, which is lit softly all around. What blocks the sky dims
#: it, `occlusion` the share it lets through.
DOME_READ_SLANG = """
float3 domes_reflected(SamplerCube prefiltered, float3 way, float level, float occlusion) {
    float3 light = from_every_way.rgb * occlusion;
    float3 radiance = from_the_domes_images.rgb;
    if (any(radiance > 0.0)) light += radiance * dome_reflection_reaching(prefiltered, way, level, occlusion);
    return light;
}

float3 domes_scattered(SamplerCube irradiance, float3 n, float occlusion) {
    float3 light = from_every_way.rgb * occlusion;
    float3 radiance = from_the_domes_images.rgb;
    if (any(radiance > 0.0)) light += radiance * dome_irradiance_reaching(irradiance, n, occlusion);
    return light;
}
"""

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
#: scene's passes read, as many as the scene has, and in a scene without lights the one a viewer opens a
#: model with, from above the camera.
SCENE_LIGHTS_SLANG = (
    SCENE_LIGHT_SLANG
    + """
int numActiveLightSources()
{
    return max(int(view.light_count), 1);
}

void light_reaching(int index, float3 position, float3 surface_normal, float3 eye, out lightshader result)
{
    if (view.light_count > 0u) {
        [branch]
        if (!LIGHTS_PAST_THOSE_AT_HAND || uint(index) < MOST_LIGHTS_AT_HAND) scene_light<LightsAtHand>(index, position, surface_normal, eye, result);
        else scene_light<LightsInTheTexture>(index, position, surface_normal, eye, result);
        return;
    }
    float3 up = (view.flags & FLAG_Z_UP) != 0u ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0);
    result.direction = normalize(-view.forward + up * 0.6);
    result.intensity = float3(2.4, 2.4, 2.4);
}
"""
)

#: The light the scene's rect and disk lights land on the fragment and send the eye off it, each in
#: its shadow: MaterialX's environment lighting adds it to the dome's,
#: so every closure lights from a whole face as it does from the whole sky. It reads
#: `AREA_LIGHT_FACES_SLANG` and `shadow_reaching`. The entry point calls `area_lights_reach` first.
AREA_LIGHTS_REACHING_SLANG = """
// How many rect and disk lights keep how much of them their shadow leaves between the closures that
// read it, a shadow being the most of what a light costs; each past them is read again by every
// closure. Which of them have been read is a bit for each.
static const uint AREA_LIGHTS_KEPT = 32u;
static float area_lights_left_by_their_shadow[AREA_LIGHTS_KEPT];
static uint area_light_shadows_read;
// What the last closure that mirrors was sent, the normal and roughness it mirrored by and the way
// it was seen along, which one that sends light back where it came from turns: the metal of a
// surface and what of it is not metal are as rough as each other.
static float3 last_mirrored;
static float4 last_mirrored_by;
static float3 last_mirrored_along;
// The share of what the surface reflects that the scene's reflections found, and how much of it the
// closure being lit shows: a light standing on an image that glows gives way to it, as they show
// the image itself.
static float reflections_found;
static float images_shown;
// Whether the closure being lit mirrors, and so is sent as much of each light as the light says.
static bool it_mirrors;
// What the last closure that scatters was sent, and the normal it scattered by with 1 after it, or 0
// before any did: a surface and the fuzz on it scatter by one normal.
static float3 last_scattered;
static float4 last_scattered_by;
// Which rect and disk lights' shadows rays found, those of `traced_shares`: none, those without a
// view in the shadow atlas, or every one of them.
static const uint NO_FACE_TRACED = 0u;
static const uint THE_REST_TRACED = 1u;
static const uint EVERY_FACE_TRACED = 2u;
static uint traced_faces;
// How much of the light of those lights, scattered and mirrored, arrives.
static float3 traced_shares[2];
THE_TRACED_SHADOWS_READ
// The share of what has landed so far that lights not worth their shadow add up to at most: each
// lands whole.
static const float WORTH_ITS_SHADOW = 0.002;
static float3 lit_position;
static float3 lit_surface_normal;

// Whether a rect or disk light of these numbers is a disk.
bool is_a_disk(float4 kind_intensity_cone_size) {
    return DISK_LIGHTS && kind_intensity_cone_size.x > 2.5;
}

bool shines_from_a_face(float4 kind_intensity_cone_size) {
    return kind_intensity_cone_size.x > 1.5 && kind_intensity_cone_size.x < 3.5;
}

// The way to the middle of the rect or disk light `light`.
float3 way_to_the_face<Records : LightRecords>(uint light) {
    return normalize(Records::texel(light, 2u).xyz - lit_position);
}

// The radiance the rect or disk light `light` sends the fragment from every
// point of its face, in its cone and before its shadow. Whether the face can land on a closure's
// own normal is the closure's to tell, as a normal map may bend it to a face the flat surface's
// horizon hides.
float3 radiance_of_a_face<Records : LightRecords>(uint light, float4 kind_intensity_cone_size) {
    float3 radiance = face_radiance<Records>(light);
    if (kind_intensity_cone_size.z > -1.5) {
        float fade = max((1.0 - kind_intensity_cone_size.z) * Records::texel(light, 2u).w, 1e-4);
        radiance *= smoothstep(kind_intensity_cone_size.z, kind_intensity_cone_size.z + fade,
                               dot(-way_to_the_face<Records>(light), Records::texel(light, 3u).xyz));
    }
    return radiance;
}

// Whether rays found the shadow of the rect or disk light `light`, which casts one.
bool is_traced<Records : LightRecords>(uint light) {
    if (traced_faces == NO_FACE_TRACED || Records::texel(light, 3u).w < 0.0) return false;
    return traced_faces == EVERY_FACE_TRACED || texel_of(THE_SHADOW_VIEWS, light).x < 0.0;
}

// Whether the surface shadows itself beyond what its triangles do, so a light whose
// shadow rays found is still to be read in that.
static const bool SHADOWS_ITSELF = false;

// How much of the rect or disk light `light` its shadow leaves, all of it where rays found that.
float left_by_the_shadow_of_a_face<Records : LightRecords>(uint light) {
    float3 l = way_to_the_face<Records>(light);
    float left = is_traced<Records>(light) ? 1.0
               : shadow_reaching(light, lit_position, lit_surface_normal, l, Records::texel(light, 2u).xyz);
    return left;
}

void area_lights_reach(float3 position, float3 surface_normal) {
    lit_position = position;
    lit_surface_normal = surface_normal;
    area_light_shadows_read = 0u;
    traced_faces = NO_FACE_TRACED;
    // Read where no shadow was traced too, times no light at all.
    traced_shares[0] = traced_shares[1] = float3(1.0, 1.0, 1.0);
    landing_on = float3(0.0, 0.0, 0.0);
    find_the_live_lights();
    reflections_found = images_shown = 0.0;
    it_mirrors = false;
    last_mirrored = float3(0.0, 0.0, 0.0);
    last_mirrored_by = float4(0.0, 0.0, 0.0, -1.0);
    last_mirrored_along = float3(0.0, 0.0, 0.0);
    last_scattered = float3(0.0, 0.0, 0.0);
    last_scattered_by = float4(0.0, 0.0, 0.0, 0.0);
}

// The rect and disk lights at hand, a bit for each light, and those of them that land on a surface
// facing `landing_on`: closures of one normal, a surface's scattering and its mirroring, find them
// once.
static const uint WORDS_AT_HAND = (MOST_LIGHTS_AT_HAND + 31u) / 32u;
static uint faces_at_hand[WORDS_AT_HAND];
static uint landing_at_hand[WORDS_AT_HAND];
static float3 landing_on;

void find_the_faces_landing_on(float3 n) {
    uint past = min(view.light_count, MOST_LIGHTS_AT_HAND);
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {
        uint faces = 0u;
        uint landing = 0u;
        for (uint light = word * 32u; light < min(past, word * 32u + 32u); light++) {
            float4 kind_intensity_cone_size = LightsAtHand::texel(light, 0u);
            if (!shines_from_a_face(kind_intensity_cone_size)) continue;
            uint its_bit = 1u << (light & 31u);
            faces |= its_bit;
            if (!face_cannot_land<LightsAtHand>(light, is_a_disk(kind_intensity_cone_size), lit_position, n)) landing |= its_bit;
        }
        faces_at_hand[word] = faces;
        landing_at_hand[word] = landing;
    }
    landing_on = n;
}

// Adds to `reaching` what the rect or disk light `light`, read from `Records`, sends a closure as
// `area_lights_reaching` says, `kept_at` the rect and disk lights before it and `without_shadows`
// what those not worth their shadow add up to, `to_the_cosine` taking a way to the cosine's space; to `traced` instead where rays found its shadow.
void add_area_light<Records : LightRecords>(uint light, uint kept_at, float3x3 to_the_cosine,
                                            inout float3 without_shadows, inout float3 reaching, inout float3 traced) {
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    float3 light_sent = radiance_of_a_face<Records>(light, kind_intensity_cone_size);
    if (images_shown > 0.0) {
        float4 stood_on = Records::texel(light, 6u);
        if (stood_on.z < 0.5 && stood_on.x > 0.5) light_sent *= 1.0 - images_shown;
    }
    if (it_mirrors) light_sent *= Records::texel(light, 5u).w;
    if (all(light_sent <= 0.0)) return;
    light_sent *= light_off(face_seen<Records>(light, is_a_disk(kind_intensity_cone_size), lit_position,
                                                to_the_cosine[0], to_the_cosine[1], to_the_cosine[2]), SCATTERED);
    bool its_shadow_is_traced = is_traced<Records>(light);
    if (its_shadow_is_traced && !SHADOWS_ITSELF) {
        traced += light_sent;
        return;
    }
    if (all(without_shadows + light_sent <= WORTH_ITS_SHADOW * (reaching + traced))) {
        without_shadows += light_sent;
        return;
    }
    uint its_bit = kept_at < AREA_LIGHTS_KEPT ? 1u << kept_at : 0u;
    float left;
    if ((area_light_shadows_read & its_bit) != 0u) {
        left = area_lights_left_by_their_shadow[kept_at & (AREA_LIGHTS_KEPT - 1u)];
    } else {
        left = left_by_the_shadow_of_a_face<Records>(light);
        if (its_bit != 0u) area_lights_left_by_their_shadow[kept_at & (AREA_LIGHTS_KEPT - 1u)] = left;
        area_light_shadows_read |= its_bit;
    }
    if (its_shadow_is_traced) traced += light_sent * left;
    else reaching += light_sent * left;
}

// What every rect and disk light lands on the fragment facing `n`, over pi, where `roughness` is
// below 0, and what it sends the eye along `v` off a GGX surface of `roughness` that reflects all
// of it otherwise. The lights at hand and those in the texture have a loop each, as one loop that
// might read either is as slow as one that reads the texture alone.
float3 area_lights_reaching(float3 n, float3 v, float roughness) {
    if (roughness < 0.0 && all(float4(n, 1.0) == last_scattered_by)) return last_scattered;
    float4 mirrored_by_now = float4(n, roughness);
    if (roughness >= 0.0 && all(mirrored_by_now == last_mirrored_by) && all(v == last_mirrored_along)) return last_mirrored;
    images_shown = roughness < 0.0 ? 0.0 : reflections_found * (1.0 - smoothstep(FADING_FROM, FADED_BY, roughness));
    it_mirrors = roughness >= 0.0;
    float3 reaching = float3(0.0, 0.0, 0.0);
    uint faces = 0u;
    float3 without_shadows = float3(0.0, 0.0, 0.0);
    float3 traced = float3(0.0, 0.0, 0.0);
    float4 fitted = roughness < 0.0 ? SCATTERED : mirrored_by(roughness, saturate(dot(n, v)));
    float3 t1, t2;
    fitted_frame(n, v, t1, t2);
    // The turn into the fitted frame and what the table does there, as one matrix for every face.
    float3x3 to_the_cosine = float3x3(fitted.x * t1 + fitted.y * n, t2, fitted.z * t1 + fitted.w * n);
    if (any(landing_on != n)) find_the_faces_landing_on(n);
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {
        uint to_add = landing_at_hand[word];
        while (to_add != 0u) {
            uint place = firstbitlow(to_add);
            to_add &= to_add - 1u;
            uint kept_at = faces + countbits(faces_at_hand[word] & ((1u << place) - 1u));
            add_area_light<LightsAtHand>(word * 32u + place, kept_at, to_the_cosine, without_shadows, reaching, traced);
        }
        faces += countbits(faces_at_hand[word]);
    }
    [branch]
    if (LIGHTS_PAST_THOSE_AT_HAND && view.light_count > MOST_LIGHTS_AT_HAND) {
        for (uint light = MOST_LIGHTS_AT_HAND; light < view.light_count; light++) {
            float4 kind_intensity_cone_size = LightsInTheTexture::texel(light, 0u);
            if (!shines_from_a_face(kind_intensity_cone_size)) continue;
            uint kept_at = faces++;
            if (face_cannot_land<LightsInTheTexture>(light, is_a_disk(kind_intensity_cone_size), lit_position, n)) continue;
            add_area_light<LightsInTheTexture>(light, kept_at, to_the_cosine, without_shadows, reaching, traced);
        }
    }
    reaching += without_shadows + traced * traced_shares[roughness < 0.0 ? 0 : 1];
    if (roughness >= 0.0) {
        last_mirrored = reaching;
        last_mirrored_by = mirrored_by_now;
        last_mirrored_along = v;
    } else {
        last_scattered = reaching;
        last_scattered_by = float4(n, 1.0);
    }
    return reaching;
}
""".replace("THE_TRACED_SHADOWS_READ", TRACED_SHADOWS_READ_SLANG).replace("THE_SHADOW_VIEWS", SHADOW_VIEWS_BINDING).replace(
    "FADING_FROM", repr(ROUGHNESS_FADING_FROM)
).replace("FADED_BY", repr(ROUGHNESS_FADED_BY))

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
_LIGHT_REACHES_THE_FRAGMENT = """    scene_reflection = scene_reflection_reaching(fragment.clip_position, fragment.camera_depth);
    scene_bounced_light = bounced_light_reaching(fragment.clip_position, fragment.camera_depth);
    scene_glow_shine = glow_shine_reaching(fragment.clip_position, fragment.camera_depth);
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
        source = _followed_by(source, _LIGHT_IN_ITS_SHADOW, " radiance *= relief_shadow(l);")
        dome_suns_read = _followed_by(dome_suns_read, _SUN_IN_ITS_SHADOW, " dome_suns_lit[sun] *= relief_shadow(towards);")
        area_lights_reaching = _followed_by(area_lights_reaching, _FACE_IN_ITS_SHADOW, " left *= relief_shadow(l);")
        area_lights_reaching = area_lights_reaching.replace("SHADOWS_ITSELF = false", "SHADOWS_ITSELF = true")
    source = _LIGHT_SAMPLE.sub(
        r"light_reaching(activeLightIndex, \1.positionWorld, normalize(\1.normalWorld), u_viewPosition, lightShader);\n"
        "            if (all(lightShader.intensity <= 0.0)) continue;",
        source,
    )
    if _names(source, "u_lightData"):
        raise MaterialXShaderNotGenerated("the generated shader reads its lights otherwise than Scene Render expects")
    source, scattered = _IRRADIANCE_RETURNED.subn(
        r"\1 + scene_bounced_light.rgb + area_lights_reaching(N, N, -1.0);\n}", source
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


def scene_render_fragment(
    shader: GeneratedMaterialShader,
    image_of_texture: "Mapping[str, int | str]",
    prelude: str,
    bindings: SceneRenderBindings,
    declarations: str = "",
    entry_lines: str = "",
    dome_reflection_occlusion: str = "1.0",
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
    hemisphere, the light of the dome's suns by their shadows where those dim it more, and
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
    lights_read = light_reaches = ""
    if not shader.unlit:
        source, lights_read = _lit_by_the_scene(source, shader, bindings, dome_reflection_occlusion, dome_scatter_occlusion)
        light_reaches = _LIGHT_REACHES_THE_FRAGMENT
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
    source = source.rstrip()[: -len(returned)] + f"    return float4(min({light}, {bindings.brightest!r}), out1.a);\n}}\n"
    return declared + source
