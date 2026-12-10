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
import re
import struct
from dataclasses import dataclass, field
from pathlib import Path

#: The `cbuffer` the generator keeps a pixel shader's values in.
PIXEL_UNIFORM_BUFFER = "pixelCB"

#: The generator's own texture type and the four helpers that read it, in the prelude it writes,
#: which the rewrite replaces with ones over a combined `Sampler2D`.
_COMBINED_SAMPLER_PRELUDE = """typealias SamplerTexture2D = Sampler2D;

float4 textureLod(Sampler2D tex, float2 uv, float lod) { return tex.SampleLevel(uv, lod); }
float4 texture(Sampler2D tex, float2 uv) { return tex.Sample(uv); }
float4 textureGrad(Sampler2D tex, float2 uv, float2 ddx_, float2 ddy_) { return tex.SampleGrad(uv, ddx_, ddy_); }
int2 textureSize(Sampler2D tex, int mipLevel)
{
    uint width, height, levels;
    tex.GetDimensions(mipLevel, width, height, levels);
    return int2(int(width), int(height));
}"""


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


# std140: the alignment and size of each MaterialX type a `cbuffer` holds.
_LAYOUT = {
    "float": (4, 4),
    "integer": (4, 4),
    "boolean": (4, 4),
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
    elif type_name in ("integer", "boolean"):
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


def vertex_data_struct(source: str) -> str:
    """The `VertexData` struct the generated pixel shader reads its varyings from."""
    match = re.search(r"struct VertexData\s*\{[^}]*\}", source)
    if match is None:
        raise MaterialXShaderNotGenerated("the generated shader declares no VertexData")
    return match.group(0) + ";"


def generated_material_shader(document: Path, material_name: "str | None" = None) -> GeneratedMaterialShader:
    """The pixel shader MaterialX's Slang generator writes for `material_name` in `document`, or
    its first material."""
    import MaterialX as mx
    from MaterialX import PyMaterialXGenShader as mx_gen
    from MaterialX import PyMaterialXGenSlang as mx_slang

    libraries = mx.createDocument()
    search_path = mx.getDefaultDataSearchPath()
    mx.loadLibraries(mx.getDefaultDataLibraryFolders(), search_path, libraries)
    doc = mx.createDocument()
    doc.importLibrary(libraries)
    try:
        mx.readFromXmlFile(doc, str(document))
    except Exception as failure:  # MaterialX raises its own kinds, each an Exception
        raise MaterialXShaderNotGenerated(f"{document} does not read: {failure}") from None
    valid, why = doc.validate()
    if not valid:
        raise MaterialXShaderNotGenerated(f"{document} is not a valid MaterialX document: {why}")
    materials = doc.getMaterialNodes()
    chosen = [m for m in materials if material_name is None or m.getName() == material_name]
    if not chosen:
        names = ", ".join(m.getName() for m in materials) or "none"
        raise MaterialXShaderNotGenerated(f"{document} holds no material `{material_name}`; it holds {names}")
    material = chosen[0]

    generator = mx_slang.SlangShaderGenerator.create()
    context = mx_gen.GenContext(generator)
    context.registerSourceCodeSearchPath(search_path)
    color_management = mx_gen.DefaultColorManagementSystem.create(generator.getTarget())
    color_management.loadLibrary(libraries)
    generator.setColorManagementSystem(color_management)
    options = context.getOptions()
    options.shaderInterfaceType = mx_gen.ShaderInterfaceType.SHADER_INTERFACE_REDUCED
    options.hwSpecularEnvironmentMethod = mx_gen.HwSpecularEnvironmentMethod.SPECULAR_ENVIRONMENT_FIS
    options.hwMaxActiveLightSources = 0
    options.targetColorSpaceOverride = "lin_rec709"
    options.fileTextureVerticalFlip = True
    try:
        shader = generator.generate(material.getName(), material, context)
    except Exception as failure:  # MaterialX raises its own kinds, each an Exception
        raise MaterialXShaderNotGenerated(
            f"MaterialX could not write a shader for `{material.getName()}`: {failure}"
        ) from None
    pixel = shader.getStage(mx_gen.PIXEL_STAGE)
    source = shader.getSourceCode(mx_gen.PIXEL_STAGE)
    rewritten, texture_names = rewritten_for_combined_samplers(source)

    textures: "dict[str, str]" = {}
    declared = []
    for block in pixel.getUniformBlocks().values():
        if block.getName() == "LightData":
            continue
        for index in range(block.size()):
            port = block[index]
            name, type_name = port.getVariable(), port.getType().getName()
            value = port.getValue().getData() if port.getValue() is not None else None
            if type_name == "filename":
                textures[name] = str(value) if value is not None else ""
                continue
            declared.append((name, type_name, _number_value(value)))
    missing = [name for name in texture_names if name not in textures]
    if missing:
        raise MaterialXShaderNotGenerated(f"the shader reads textures MaterialX names no file for: {missing}")
    key = hashlib.sha256((mx.getVersionString() + rewritten).encode()).hexdigest()
    return GeneratedMaterialShader(rewritten, vertex_data_struct(source), textures, std140_members(declared), key)


def _number_value(value: object) -> object:
    """A MaterialX value as numbers: a vector or matrix as its sequence, a bool or number as is."""
    if value is None or isinstance(value, (bool, int, float)):
        return value
    if hasattr(value, "asTuple"):
        return value.asTuple()  # type: ignore[attr-defined]
    try:
        return tuple(value)  # type: ignore[arg-type]
    except TypeError:
        return None
