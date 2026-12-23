# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""An OpenColorIO transform run on the GPU: OCIO writes the transform's shader, and a graphics
kernel runs it over a picture.

OCIO writes the shader as HLSL, which Slang compiles. Two declarations change shape on the way
in, and none of OCIO's color maths does:

- each texture OCIO pairs with a sampler (`Texture2D t; SamplerState tSampler;`, read as
  `t.Sample(tSampler, uv)`) becomes one combined sampler (`Sampler2D t;`, read as
  `t.Sample(uv)`), the kind a graphics kernel binds;
- the live values of a dynamic property (exposure, a grade's controls) become fields of the
  kernel's push constants, so a change reaches the next frame with no new shader.

It needs NumPy and OpenColorIO, which a package that runs OCIO transforms brings; nothing else
in `tatolab.sdk` imports this module.

A transform's lookup tables are uploaded once: a 1D table as a 2D texture, and a 3D table, such
as a `.cube` file's, as a volume drawn slice by slice from the table's values.
"""

from __future__ import annotations

import importlib
import math
import re
import struct
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Any

import numpy

from . import log
from ._frame_program_refused import FrameProgramRefused
from .color_info import ColorInfo
from .color_config import the_color_space_a_view_writes
from .image_frame import TextureToWrite

__all__ = [
    "FULL_SCREEN_TRIANGLE_SLANG",
    "FUNCTION_NAME",
    "MOST_LIVE_VALUE_BYTES",
    "MOST_STACKED_ROWS",
    "OCIO",
    "PICTURE_BINDING",
    "RESOURCE_PREFIX",
    "STACKED_SLICES_BINDING",
    "STRENGTH_LIVE_VALUE",
    "TABLE_FORMAT",
    "TABLE_USAGE",
    "VOLUME_USAGE",
    "LiveValue",
    "OcioGpuTransform",
    "OcioShader",
    "OcioShaderRefused",
    "RequestedOcioTransform",
    "TransformsDrawnFromTheFrame",
    "as_table_texels",
    "display_color",
    "display_view_transform",
    "from_the_recorded_code_values",
    "is_a_cameras_log_space",
    "is_display_color",
    "pack_live_values",
    "rgba_rows",
    "shader_description",
    "shader_of",
]

#: OpenColorIO, a compiled module with no type information, so typed as `Any`.
OCIO: Any = importlib.import_module("PyOpenColorIO")

#: The name OCIO gives the function the shader calls, and the prefix of every resource it declares.
FUNCTION_NAME = "ocio_transform"
RESOURCE_PREFIX = "ocio"
#: The binding the kernel reads the picture through.
PICTURE_BINDING = "ocio_picture"
#: The live value a kernel made `with_strength` mixes the transformed picture by: 0 is the
#: picture as it came, 1 the picture fully transformed.
STRENGTH_LIVE_VALUE = "ocio_strength"
#: The format every lookup table is uploaded in: filterable on every GPU the runtime draws on.
TABLE_FORMAT = "rgba16_float"
TABLE_USAGE = ["texture_binding"]
VOLUME_USAGE = ["render_attachment", "texture_binding"]
#: The binding the volume copy reads a 3D table's slices through, stacked one under another.
STACKED_SLICES_BINDING = "ocio_stacked_slices"
#: The most rows one stack of slices takes: every GPU the runtime draws on makes a 2D texture
#: this tall, so a 129-edge table, OCIO's largest, is staged a stack at a time.
MOST_STACKED_ROWS = 4096
#: The most bytes of live values a kernel's push constants hold: what every Vulkan device takes,
#: as the engine's shader nodes keep to.
MOST_LIVE_VALUE_BYTES = 128

FULL_SCREEN_TRIANGLE_SLANG = """
float4 main(uint corner : SV_VulkanVertexID) : SV_Position {
    float2 at = float2(float((corner << 1u) & 2u), float(corner & 2u));
    return float4(at * 2.0 - 1.0, 0.0, 1.0);
}
"""

#: Draws one slice of a volume from rows `slice * height` on of the stacked slices.
_VOLUME_SLICE_COPY_SLANG = f"""
struct Slice {{ uint index; uint height; }};
[[vk::push_constant]] ConstantBuffer<Slice> slice;
[[vk::binding(0, 0)]] Sampler2D {STACKED_SLICES_BINDING};
float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 at = int2(position.xy) + int2(0, int(slice.index * slice.height));
    return {STACKED_SLICES_BINDING}.Load(int3(at, 0));
}}
"""

_TEXTURE_DECLARATION = re.compile(r"^(Texture[23]D)\s+(\w+);\s*\nSamplerState\s+(\w+);\s*$", re.MULTILINE)
_UNIFORM_DECLARATION = re.compile(r"^uniform\s+(\w+)\s+(\w+)\s*(\[\s*\d+\s*\])?\s*;\s*$", re.MULTILINE)


class OcioShaderRefused(ValueError):
    """A transform whose shader this module cannot run, saying why."""


@dataclass(frozen=True)
class LiveValue:
    """One live value of a transform, as the kernel's push constants hold it: its OCIO uniform
    name, its type, and where it sits."""

    name: str
    kind: str
    offset: int


@dataclass(frozen=True)
class OcioShader:
    """A transform's shader as a graphics kernel runs it: the fragment source, its live values
    and the size of the push constants holding them, and the lookup tables it binds by name."""

    fragment_source: str
    live_values: "tuple[LiveValue, ...]"
    push_constant_size: int
    tables: "tuple[str, ...]"
    volumes: "tuple[str, ...]"


#: The largest finite 32-bit float.
_LARGEST_FLOAT = float(numpy.finfo(numpy.float32).max)

#: The bytes each live value's kind takes, and how it is packed.
_LIVE_VALUE_SIZES = {"float": 4, "uint": 4, "int": 4, "float3": 12}


def _push_constant_layout(uniforms: "Sequence[tuple[str, str]]") -> "tuple[list[LiveValue], int, list[str]]":
    """Where each of `uniforms`, `(name, kind)`, sits in the push constants, and the struct fields
    that put it there. Each three-component value starts on 16 bytes and is followed by a scalar
    or a pad filling its 16, so std430 and scalar layout place every field alike."""
    vectors = [uniform for uniform in uniforms if uniform[1] == "float3"]
    scalars = [uniform for uniform in uniforms if uniform[1] != "float3"]
    placed: "list[LiveValue]" = []
    fields: "list[str]" = []
    offset = 0
    for index, (name, kind) in enumerate(vectors):
        placed.append(LiveValue(name, kind, offset))
        fields.append(f"    float3 {name};")
        if scalars:
            scalar_name, scalar_kind = scalars.pop(0)
            placed.append(LiveValue(scalar_name, scalar_kind, offset + 12))
            fields.append(f"    {scalar_kind} {scalar_name};")
        else:
            fields.append(f"    float ocio_pad_{index};")
        offset += 16
    for name, kind in scalars:
        placed.append(LiveValue(name, kind, offset))
        fields.append(f"    {kind} {name};")
        offset += 4
    return placed, offset, fields


def shader_of(shader_text: str, with_strength: bool = False, premultiplied: bool = False) -> OcioShader:
    """The kernel's fragment source for OCIO's HLSL `shader_text`, made with function name
    `FUNCTION_NAME`. `with_strength` adds the live value `STRENGTH_LIVE_VALUE`, which mixes the
    picture as it came with the picture transformed. `premultiplied`, for a picture whose color
    is premultiplied by its alpha: the color is divided by the alpha before the transform and
    multiplied by it after, so an edge is transformed as the color it is of. Raises `OcioShaderRefused` for a live value that is an array, which only a
    dynamic curve has: make the curve non-dynamic, and its values are written into the shader."""
    tables: "list[str]" = []
    volumes: "list[str]" = []

    def combined(match: "re.Match[str]") -> str:
        kind, texture, sampler = match.groups()
        if sampler != f"{texture}Sampler":
            raise OcioShaderRefused(f"OCIO paired texture {texture} with sampler {sampler}, not {texture}Sampler")
        (volumes if kind == "Texture3D" else tables).append(texture)
        return f"{'Sampler3D' if kind == 'Texture3D' else 'Sampler2D'} {texture};"

    text = _TEXTURE_DECLARATION.sub(combined, shader_text)
    for texture in (*tables, *volumes):
        text = re.sub(rf"\b{texture}\.Sample(\w*)\(\s*{texture}Sampler\s*,\s*", rf"{texture}.Sample\1(", text)
        if f"{texture}Sampler" in text:
            raise OcioShaderRefused(f"OCIO reads texture {texture} in a way this module does not combine")

    uniforms: "list[tuple[str, str]]" = []
    defines: "list[str]" = []

    def live(match: "re.Match[str]") -> str:
        kind, name, array = match.groups()
        if array is not None:
            raise OcioShaderRefused(
                f"the transform's live value {name} is an array, which push constants do not hold; "
                "make the transform that owns it non-dynamic"
            )
        if kind == "bool":
            uniforms.append((name, "uint"))
            defines.append(f"#define {name} (ocio_live.{name} != 0u)")
        elif kind in _LIVE_VALUE_SIZES:
            uniforms.append((name, kind))
            defines.append(f"#define {name} ocio_live.{name}")
        else:
            raise OcioShaderRefused(f"the transform's live value {name} is a {kind}, which this module does not pack")
        return ""

    text = _UNIFORM_DECLARATION.sub(live, text)
    if with_strength:
        uniforms.append((STRENGTH_LIVE_VALUE, "float"))
    placed, size, fields = _push_constant_layout(uniforms)
    if size > MOST_LIVE_VALUE_BYTES:
        raise OcioShaderRefused(
            f"the transform's live values take {size} bytes, more than the {MOST_LIVE_VALUE_BYTES} a "
            f"kernel's push constants hold ({', '.join(name for name, _ in uniforms)}); make one of "
            "its dynamic transforms non-dynamic"
        )
    live_block = ""
    if fields:
        live_block = (
            "struct OcioLiveValues {\n"
            + "\n".join(fields)
            + "\n};\n[[vk::push_constant]] ConstantBuffer<OcioLiveValues> ocio_live;\n"
            + "\n".join(defines)
            + "\n"
        )
    transformed = f"{FUNCTION_NAME}(picture)"
    if with_strength:
        transformed = f"lerp(picture, {transformed}, ocio_live.{STRENGTH_LIVE_VALUE})"
    fragment = (
        f"[[vk::binding(0, 0)]] Sampler2D {PICTURE_BINDING};\n"
        + live_block
        + text
        + f"""
float4 main(float4 position : SV_Position) : SV_Target0 {{
    float4 picture = {PICTURE_BINDING}.Load(int3(int2(position.xy), 0));
    {"" if not premultiplied else "float coverage = picture.a;"}
    {"" if not premultiplied else "if (coverage <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);"}
    {"" if not premultiplied else "picture = float4(picture.rgb / coverage, 1.0);"}
    float4 transformed = {transformed};
    return {"transformed" if not premultiplied else "float4(transformed.rgb * coverage, coverage)"};
}}
"""
    )
    return OcioShader(fragment, tuple(placed), size, tuple(tables), tuple(volumes))


def pack_live_values(shader: OcioShader, uniforms: "dict[str, Any]", strength: float = 1.0) -> bytes:
    """The push constants holding each of `shader`'s live values, read from OCIO's uniforms
    `uniforms` by name, and `strength` for a shader made `with_strength`, little-endian."""
    packed = bytearray(shader.push_constant_size)
    for value in shader.live_values:
        if value.name == STRENGTH_LIVE_VALUE:
            struct.pack_into("<f", packed, value.offset, min(max(strength, 0.0), 1.0))
            continue
        uniform = uniforms[value.name]
        if value.kind == "float3":
            struct.pack_into("<3f", packed, value.offset, *uniform.getFloat3())
        elif value.kind == "float":
            # A double past a float's range, such as a clamp left open, is a float's infinity,
            # as OCIO's own shaders read it.
            number = uniform.getDouble()
            if abs(number) > _LARGEST_FLOAT:
                number = math.copysign(math.inf, number)
            struct.pack_into("<f", packed, value.offset, number)
        elif value.kind == "uint":
            struct.pack_into("<I", packed, value.offset, 1 if uniform.getBool() else 0)
        else:
            struct.pack_into("<i", packed, value.offset, int(uniform.getDouble()))
    return bytes(packed)


def rgba_rows(values: Sequence[float], channel: Any, width: int, rows: int) -> numpy.ndarray:
    """A table's values as `rows` rows of `width` RGBA texels: a red-channel table's value in
    red, green and blue, an RGB table's three, and alpha 1."""
    flat = numpy.asarray(values, dtype=numpy.float32)
    rgba = numpy.ones((rows * width, 4), dtype=numpy.float32)
    if channel == OCIO.GpuShaderDesc.TEXTURE_RED_CHANNEL:
        rgba[:, :3] = flat[: rows * width, None]
    else:
        rgba[:, :3] = flat[: rows * width * 3].reshape(-1, 3)
    return rgba.reshape(rows, width, 4)


def shader_description(config: Any, transform: Any) -> Any:
    """`transform`'s shader in `config` as OCIO writes it for this module: HLSL, its function
    named `FUNCTION_NAME`, and its 1D tables as 2D textures, the shape a kernel binds."""
    description = OCIO.GpuShaderDesc.CreateShaderDesc(
        language=OCIO.GPU_LANGUAGE_HLSL_DX11, functionName=FUNCTION_NAME, resourcePrefix=RESOURCE_PREFIX
    )
    description.setAllowTexture1D(False)
    # OCIO's own API names the transform as built for a device this way.
    config.getProcessor(transform).getDefaultGPUProcessor().extractGpuShaderInfo(description)
    return description


def as_table_texels(rows: numpy.ndarray) -> numpy.ndarray:
    """A table's rows as the 16-bit floats it is uploaded in. Raises `OcioShaderRefused` for a
    value past what a 16-bit float holds, which the upload would turn into infinity."""
    with numpy.errstate(over="ignore"):
        halves = rows.astype(numpy.float16)
    if not numpy.isfinite(halves).all():
        largest = float(numpy.abs(rows[numpy.isfinite(rows)]).max(initial=0.0))
        raise OcioShaderRefused(
            f"the transform's lookup table holds values up to {largest:g}, past the "
            f"{float(numpy.finfo(numpy.float16).max):g} the table's 16-bit floats hold"
        )
    return halves


def _write_rows(table_texture: Any, rows: numpy.ndarray) -> None:
    halves = as_table_texels(rows)
    table_texture.lock(read_only=False)
    try:
        table_texture.as_numpy()[: rows.shape[0], : rows.shape[1]] = halves
    finally:
        table_texture.unlock()


class OcioGpuTransform:
    """OCIO `transform` in `config` as a kernel that draws a picture into a target of
    `output_format`, with its lookup tables uploaded. Built with full GPU access, as a node's
    computed value; `draw_arguments` is what each frame's draw takes."""

    def __init__(
        self,
        gpu_full: Any,
        config: Any,
        transform: Any,
        output_format: str,
        label: str = "ocio-transform",
        with_strength: bool = False,
    ) -> None:
        self._description = shader_description(config, transform)
        self.shader = shader_of(self._description.getShaderText(), with_strength)
        arguments, textures, volumes = _kernel_arguments(self._description, self.shader, output_format, label)
        self.kernel = gpu_full.create_graphics_kernel(**arguments)
        self._tables: "dict[str, Any]" = {}
        try:
            for name, texture in textures.items():
                self._tables[name] = _upload_table(gpu_full, texture)
            if volumes:
                volume_slice_copy_kernel = gpu_full.create_graphics_kernel(**_volume_slice_copy_arguments(label))
                for name, texture in volumes.items():
                    self._tables[name] = _upload_volume(gpu_full, volume_slice_copy_kernel, texture)
        except BaseException:
            self.close()
            raise

    def dynamic_property(self, kind: Any) -> Any:
        """The transform's dynamic property of `kind`, such as `OCIO.DYNAMIC_PROPERTY_EXPOSURE`:
        set it, and the next `draw_arguments` carries the new value."""
        return self._description.getDynamicProperty(kind)

    def draw_arguments(self, picture: Any, target: Any, extent: Any, strength: float = 1.0) -> "dict[str, Any]":
        """The arguments the kernel's draw takes to draw `picture` transformed into `target`,
        `extent` its width and height or a frame program's extent rule, with the dynamic
        properties' values as they are now, mixed by `strength` when the kernel was made
        `with_strength`."""
        return _draw_arguments(self._description, self.shader, self._tables, picture, target, extent, strength)

    def close(self) -> None:
        for handle in self._tables.values():
            handle.close()
        self._tables = {}


class RequestedOcioTransform:
    """OCIO `transform` in `config` as a kernel that draws a picture into a target of
    `output_format`, asked for from a node's frame, as when the transform depends on what a frame
    brings, such as the color space a picture names: its kernel is built off the frame, and it is
    `ready` once that kernel is built and its lookup tables are uploaded."""

    def __init__(
        self,
        gpu: Any,
        config: Any,
        transform: Any,
        output_format: str,
        label: str = "ocio-transform",
        premultiplied: bool = False,
    ) -> None:
        self._description = shader_description(config, transform)
        self.shader = shader_of(self._description.getShaderText(), premultiplied=premultiplied)
        arguments, textures, volumes = _kernel_arguments(self._description, self.shader, output_format, label)
        self._request = gpu.request_graphics_kernel(**arguments)
        self._volume_request = gpu.request_graphics_kernel(**_volume_slice_copy_arguments(label)) if volumes else None
        self._waiting_volumes = volumes
        self._tables: "dict[str, Any]" = {}
        try:
            for name, texture in textures.items():
                self._tables[name] = _upload_table(gpu, texture)
        except BaseException:
            self.close()
            raise

    @property
    def refusal(self) -> "str | None":
        """Why the engine refused to build a kernel it needs; `None` while none was refused."""
        for request in (self._request, self._volume_request):
            if request is not None and request.state == "refused":
                return str(request.refusal)
        return None

    def ready(self, gpu: Any) -> bool:
        """Whether it draws now: its kernel built and its tables uploaded, a 3D table uploaded
        here once the kernel that draws it in is built."""
        if self._waiting_volumes and self._volume_request is not None and self._volume_request.state == "ready":
            volume_slice_copy_kernel = self._volume_request.kernel()
            # Each let go of as it is uploaded, so one that fails leaves the others held once.
            for name in list(self._waiting_volumes):
                self._tables[name] = _upload_volume(gpu, volume_slice_copy_kernel, self._waiting_volumes[name])
                del self._waiting_volumes[name]
        return not self._waiting_volumes and self._request.state == "ready"

    @property
    def kernel(self) -> Any:
        """The kernel, once `ready`."""
        return self._request.kernel()

    def draw_arguments(self, picture: Any, target: Any, extent: Any) -> "dict[str, Any]":
        """The arguments the kernel's draw takes to draw `picture` transformed into `target`,
        `extent` its width and height or a frame program's extent rule."""
        return _draw_arguments(self._description, self.shader, self._tables, picture, target, extent)

    def close(self) -> None:
        for handle in self._tables.values():
            handle.close()
        self._tables = {}


def _kernel_arguments(
    description: Any, shader: OcioShader, output_format: str, label: str
) -> "tuple[dict[str, Any], dict[str, Any], dict[str, Any]]":
    """What building `shader`'s kernel takes, drawing into `output_format`, and the 2D and 3D
    lookup tables `description` names, each by its binding."""
    samplers: "dict[str, Any]" = {PICTURE_BINDING: {"filter": "nearest"}}
    textures = {texture.textureName: texture for texture in description.getTextures()}
    volumes = {texture.textureName: texture for texture in description.get3DTextures()}
    for name, texture in (*textures.items(), *volumes.items()):
        filtering = "nearest" if texture.interpolation == OCIO.INTERP_NEAREST else "linear"
        samplers[name] = {"filter": filtering}
    arguments = {
        "color_attachment_formats": [output_format],
        "vertex_source": FULL_SCREEN_TRIANGLE_SLANG,
        "fragment_source": shader.fragment_source,
        "push_constant_size": shader.push_constant_size,
        "samplers": samplers,
        "label": label,
    }
    return arguments, textures, volumes


def _volume_slice_copy_arguments(label: str) -> "dict[str, Any]":
    """What building the kernel that draws a 3D table's slices in takes."""
    return {
        "color_attachment_formats": [TABLE_FORMAT],
        "vertex_source": FULL_SCREEN_TRIANGLE_SLANG,
        "fragment_source": _VOLUME_SLICE_COPY_SLANG,
        "push_constant_size": 8,
        "label": f"{label}-volume-copy",
    }


def _draw_arguments(
    description: Any,
    shader: OcioShader,
    tables: "dict[str, Any]",
    picture: Any,
    target: Any,
    extent: Any,
    strength: float = 1.0,
) -> "dict[str, Any]":
    """The arguments `shader`'s kernel's draw takes to draw `picture` transformed into `target`,
    with `description`'s dynamic properties' values as they are now."""
    uniforms = dict(description.getUniforms())
    return {
        "bindings": {PICTURE_BINDING: picture, **tables},
        "color_targets": [target],
        "extent": extent,
        "vertex_count": 3,
        "push_constants": pack_live_values(shader, uniforms, strength) if shader.push_constant_size else None,
    }


def _upload_table(gpu: Any, texture: Any) -> Any:
    rows = rgba_rows(texture.getValues(), texture.channel, texture.width, max(texture.height, 1))
    handle = gpu.acquire_texture(
        texture.width, max(texture.height, 1), TABLE_FORMAT, TABLE_USAGE, stays_in_the_node=True
    )
    try:
        _write_rows(handle, rows)
    except BaseException:
        handle.close()
        raise
    return handle


def _upload_volume(gpu: Any, volume_slice_copy_kernel: Any, texture: Any) -> Any:
    """A 3D table as a volume, each slice drawn from its rows of the table's values, staged a
    stack of at most `MOST_STACKED_ROWS` rows at a time."""
    edge = texture.edgeLen
    # OCIO's values run along the texture's x fastest, then y, then its slices.
    rows = rgba_rows(texture.getValues(), OCIO.GpuShaderDesc.TEXTURE_RGB_CHANNEL, edge, edge * edge)
    slices_per_stack = max(1, MOST_STACKED_ROWS // edge)
    volume = gpu.acquire_texture(edge, edge, TABLE_FORMAT, VOLUME_USAGE, depth=edge)
    try:
        for first in range(0, edge, slices_per_stack):
            count = min(slices_per_stack, edge - first)
            stacked = gpu.acquire_texture(edge, count * edge, TABLE_FORMAT, TABLE_USAGE, stays_in_the_node=True)
            try:
                _write_rows(stacked, rows[first * edge : (first + count) * edge])
                for index in range(count):
                    volume_slice_copy_kernel.draw(
                        bindings={STACKED_SLICES_BINDING: stacked},
                        color_targets=[volume],
                        extent=(edge, edge),
                        vertex_count=3,
                        push_constants=struct.pack("<II", index, edge),
                        color_target_array_layers=[first + index],
                    )
            finally:
                stacked.close()
    except BaseException:
        volume.close()
        raise
    return volume


def display_view_transform(config: Any, space: str, display: str, view: str) -> Any:
    """OCIO's transform from `space` to `display` through `view` in `config`. Raises
    `ValueError` naming what the config holds where it holds no such color space, display or
    view."""
    if config.getColorSpace(space) is None:
        raise ValueError(f"the picture is in {space!r}, a color space the config does not hold")
    displays = list(config.getDisplays())
    if display not in displays:
        raise ValueError(f"the config has no display {display!r}; it has {', '.join(displays)}")
    views = list(config.getViews(display))
    if view not in views:
        raise ValueError(f"the display {display!r} has no view {view!r}; it has {', '.join(views)}")
    return OCIO.DisplayViewTransform(src=space, display=display, view=view)


def display_color(config: Any, display: str, view: str) -> ColorInfo:
    """The color of the picture `view` on `display` writes: the display's color space by name,
    and for an sRGB display, its H.273 axes."""
    space = the_color_space_a_view_writes(config, display, view)
    if space == "sRGB - Display":
        return ColorInfo(primaries="bt709", transfer="srgb", range="full", space=space)
    return ColorInfo(range="full", space=space or None)


def is_display_color(config: Any, space: str) -> bool:
    """Whether `space` is one of `config`'s display color spaces: a picture already in the
    color a screen shows."""
    described = config.getColorSpace(space)
    return described is not None and described.getReferenceSpaceType() == OCIO.REFERENCE_SPACE_DISPLAY


def from_the_recorded_code_values(config: Any, space: str, color: Any, transform: Any) -> Any:
    """`transform`, reading a picture in `space` whose color is `color`, first taking it back to
    the code values its camera recorded where `space` is a camera's log space in `config` and the
    picture was decoded from video levels (its range `limited`).

    A camera's log curve, such as S-Log3, is defined on the 10-bit code values the camera
    recorded, over 1023. A decoder stretches video levels to full range, each value then being
    `(code - 64) / 876`, so this takes it back exactly as `(64 + 876 * value) / 1023`, whatever
    depth the picture was decoded at. A camera's log space is a log space in one of the config's
    `Input/` families; ACEScct, ADX and DaVinci Intermediate are written by software, which maps
    their whole curve to video levels, so a decoder's full-range value already is theirs."""
    if getattr(color, "range", None) != "limited":
        return transform
    described = config.getColorSpace(space)
    if described is None or not is_a_cameras_log_space(described):
        return transform
    to_the_recorded_code_values = OCIO.MatrixTransform()
    to_the_recorded_code_values.setMatrix([876 / 1023, 0, 0, 0, 0, 876 / 1023, 0, 0, 0, 0, 876 / 1023, 0, 0, 0, 0, 1])
    to_the_recorded_code_values.setOffset([64 / 1023, 64 / 1023, 64 / 1023, 0])
    return OCIO.GroupTransform([to_the_recorded_code_values, transform])


def is_a_cameras_log_space(described: Any) -> bool:
    """Whether the OCIO color space `described` is a log curve a camera records, such as S-Log3."""
    return (
        described.getEncoding() == "log"
        and described.getFamily().startswith("Input/")
        and "Intermediate" not in described.getName()
    )


#: The most pass lists a `BatchesAwaitingTheirGpuTimes` awaits: past it the oldest is no longer
#: awaited, as one whose times never arrive, a list the engine dropped among them.
MOST_BATCHES_AWAITING_THEIR_GPU_TIMES = 16


class BatchesAwaitingTheirGpuTimes:
    """The pass lists one kind of work submitted whose GPU times have not arrived yet, by their
    `batch_number`. A list's GPU times arrive, pass by pass and by name, with a later list's
    reply, which carries the times of every list of the node found complete, such as a lone draw
    filling a lookup table; only the times of lists this kind of work submitted are its own. At
    most `MOST_BATCHES_AWAITING_THEIR_GPU_TIMES` are awaited, the oldest let go of first."""

    def __init__(self) -> None:
        self._awaiting: "set[int]" = set()

    def gpu_times_of_each_pass_arrived_with(self, pass_list: Any) -> "list[list[tuple[str, float]]]":
        """Note `pass_list`, just run, as one awaiting its times, then answer, for each awaited
        list whose times its reply carries, its own among them when the engine waited on it, the
        GPU's milliseconds on each of its passes by the pass's name."""
        if pass_list.batch_number is not None:
            self._awaiting.add(pass_list.batch_number)
        arrived: "list[list[tuple[str, float]]]" = []
        for completed in pass_list.gpu_times_of_completed_batches:
            if completed.batch_number in self._awaiting:
                self._awaiting.discard(completed.batch_number)
                if completed.gpu_time_of_each_pass is not None:
                    arrived.append(list(completed.gpu_time_of_each_pass))
        while len(self._awaiting) > MOST_BATCHES_AWAITING_THEIR_GPU_TIMES:
            self._awaiting.discard(min(self._awaiting))
        return arrived

    def gpu_milliseconds_arrived_with(self, pass_list: Any) -> "list[float]":
        """As `gpu_times_of_each_pass_arrived_with`, each arrived list's passes summed into the
        GPU's milliseconds on the whole list."""
        return [
            sum(milliseconds for _, milliseconds in passes)
            for passes in self.gpu_times_of_each_pass_arrived_with(pass_list)
        ]


class TransformsDrawnFromTheFrame:
    """The OCIO transforms a node draws each frame with when what it draws depends on the frame,
    such as the color space a picture names: each asked for from the frame the first time it is
    wanted and kept, with the color space it hands on, the last `most_kept` asked for, so
    switching back builds nothing again; one OCIO or the module refuses is remembered, so it is
    not built again each frame; and whether the node hands anything on, said once each time that
    changes. Every picture is read as premultiplied by its alpha.

    What a viewer draws through the display's view is one frame program, named by `label`, declared
    for the transform and the picture's format: a frame names its picture and its size alone, and a
    new transform or format declares the program again."""

    def __init__(self, node_title: str, output_format: str, label: str, most_kept: int = 4) -> None:
        self._node_title = node_title
        self._output_format = output_format
        self._label = label
        #: What its draws' GPU time is reported as: its kernels' label in words, such as
        #: `output transform`.
        self.timing = label.replace("-", " ")
        self._most_kept = most_kept
        # Each transform and the color space it hands on, by what it is for, the last asked for
        # last.
        self._kept: "dict[Any, tuple[RequestedOcioTransform, str]]" = {}
        # The last transform refused, by what it was for, and why.
        self._refused: "tuple[Any, str] | None" = None
        self._not_ready: "str | None" = None
        # Color spaces of the config the runtime has no name for, warned about once each.
        self._unnamed: "set[str]" = set()
        # The batches `draw` submitted whose GPU times have not arrived yet.
        self._batches_awaiting_their_gpu_times = BatchesAwaitingTheirGpuTimes()
        # The program each frame is drawn by, its imported picture, and the transform, picture
        # format and output ring it was declared for; `None` where the next frame declares it.
        self._program: Any = None
        self._picture_imported: Any = None
        self._declared_for: "tuple[RequestedOcioTransform, str, Any] | None" = None
        # The timestamp of each picture the program was named since the one it read last, itself
        # among them, by its surface id, oldest first.
        self._timestamps_ns_named: "dict[str, int]" = {}
        # The picture the program read last, by its surface id.
        self._read_last: "str | None" = None
        # The newest picture named, held while the program has not read it.
        self._named_and_not_read: Any = None

    def report_why_nothing_is_handed_on(self, frame_ctx: Any, why: "str | None") -> None:
        """Say `why` the node hands nothing on, or that it does again with `None`, once each time
        it changes."""
        if why != self._not_ready:
            if why is None:
                frame_ctx.report_ready()
            else:
                frame_ctx.report_not_ready(f"{self._node_title} hands nothing on: {why}")
            self._not_ready = why

    def ready_transform(
        self,
        frame_ctx: Any,
        key: Any,
        config: Any,
        transform_of: "Callable[[], tuple[Any, str]]",
        waiting_for: str,
    ) -> "tuple[RequestedOcioTransform, str] | None":
        """The transform `key` stands for, and the color space it hands on, once it is ready to
        draw: OCIO's transform and that name as `transform_of()` gives them in `config`, asked for
        the first time `key` is. `None` meanwhile, saying `waiting_for`, or where `transform_of`
        raises `ValueError` or OCIO refuses the transform, saying why."""
        if self._refused is not None and self._refused[0] == key:
            self.report_why_nothing_is_handed_on(frame_ctx, self._refused[1])
            return None
        kept = self._kept.pop(key, None)
        if kept is None:
            try:
                transform, named = transform_of()
                kept = (
                    RequestedOcioTransform(
                        frame_ctx.gpu_limited_access,
                        config,
                        transform,
                        self._output_format,
                        label=self._label,
                        premultiplied=True,
                    ),
                    named,
                )
            except (ValueError, OcioShaderRefused, OCIO.Exception) as why:
                self._refused = (key, str(why))
                self.report_why_nothing_is_handed_on(frame_ctx, str(why))
                return None
            while len(self._kept) >= self._most_kept:
                self._kept.pop(next(iter(self._kept)))[0].close()
        self._kept[key] = kept
        requested = kept[0]
        if requested.refusal is not None:
            self.report_why_nothing_is_handed_on(frame_ctx, f"the GPU refused its transform: {requested.refusal}")
            return None
        if not requested.ready(frame_ctx.gpu_limited_access):
            self.report_why_nothing_is_handed_on(frame_ctx, waiting_for)
            return None
        self.report_why_nothing_is_handed_on(frame_ctx, None)
        return kept

    def _frame_to_draw(self, newest: Any) -> Any:
        """The picture a run draws: `newest`, the one it read from its input, or where nothing
        newer arrived, the one named before that the program did not read, the GPU having yet to
        finish it or the frame having been dropped; `None` with neither."""
        if newest is not None:
            self._named_and_not_read = None
            return newest
        return self._named_and_not_read

    def draw_through_the_display_view(
        self,
        frame_ctx: Any,
        frame: Any,
        space: str,
        display_view: "tuple[str, str]",
        followed_config: "tuple[Any, Any]",
        output_ring: Any,
        output: Any,
    ) -> None:
        """Draw `frame`, read as in `space`, to the display through the view `display_view`
        names, `(display, view)`, in the followed config `(known_by, config)`, into the next
        texture of `output_ring`, and write it to `output` in the display's color once its
        transform is ready: what Output transform hands on."""
        ready = self._ready_through_the_display_view(frame_ctx, frame, space, display_view, followed_config)
        if ready is None:
            return
        target = output_ring.next_texture_for_this_frame(frame_ctx.gpu_limited_access, frame.width, frame.height)
        self.draw(frame_ctx, ready, frame, target, self.timing)
        self.hand_on(output, target, display_color(followed_config[1], *display_view), frame.timestamp_ns)

    def _draw_through_the_display_view_by_the_program(
        self,
        frame_ctx: Any,
        frame: Any,
        space: str,
        display_view: "tuple[str, str]",
        followed_config: "tuple[Any, Any]",
        output_ring: Any,
        output: Any,
    ) -> None:
        """As `draw_through_the_display_view`, by the frame program. A `frame` of a node on another
        rate that the GPU still writes is not waited for: the picture before it is drawn, written
        with its own timestamp unless it was before, and `_frame_to_draw` answers `frame` again."""
        ready = self._ready_through_the_display_view(frame_ctx, frame, space, display_view, followed_config)
        if ready is None:
            return
        drawn = self._draw_by_the_program(frame_ctx, ready, frame, output_ring)
        if drawn is not None:
            self.hand_on(output, drawn[0], display_color(followed_config[1], *display_view), drawn[1])

    def _ready_through_the_display_view(
        self,
        frame_ctx: Any,
        frame: Any,
        space: str,
        display_view: "tuple[str, str]",
        followed_config: "tuple[Any, Any]",
    ) -> "RequestedOcioTransform | None":
        """The transform `frame` is drawn through, read as in `space`, once it is ready."""
        display, view = display_view
        config_known_by, config = followed_config
        ready = self.ready_transform(
            frame_ctx,
            (config_known_by, getattr(frame.color, "range", None), space, display, view),
            config,
            lambda: (
                from_the_recorded_code_values(
                    config, space, frame.color, display_view_transform(config, space, display, view)
                ),
                "",
            ),
            f"its transform to {display} through {view} is still being built",
        )
        return None if ready is None else ready[0]

    def draw(self, frame_ctx: Any, transform: RequestedOcioTransform, frame: Any, target: Any, timing: str) -> None:
        """Draw `frame` through `transform` into `target`, reporting as `timing` the GPU's time on
        each of these draws whose times arrived with it: a pass list's times arrive with a later
        list's reply, or its own when the engine waited on it."""
        gpu = frame_ctx.gpu_limited_access
        with gpu.pass_list() as frame_passes:
            frame_passes.draw(
                transform.kernel, **transform.draw_arguments(frame.surface_id, target, (frame.width, frame.height))
            )
        for milliseconds in self._batches_awaiting_their_gpu_times.gpu_milliseconds_arrived_with(frame_passes):
            frame_ctx.report_timing(timing, milliseconds)

    def _draw_by_the_program(
        self, frame_ctx: Any, transform: RequestedOcioTransform, frame: Any, output_ring: Any
    ) -> "tuple[Any, int] | None":
        """Draw `frame`, or the picture before it while the GPU has yet to finish `frame`, through
        `transform` into the next texture of `output_ring`, at the frame's size, and answer that
        texture and the timestamp of the picture drawn, or `None` for the picture before it drawn
        already, reporting as `timing` the GPU's time on each of these draws whose times arrived
        with it. The frame of a runtime older than this SDK may not say what it read, and is taken
        to have read `frame`."""
        if self._program is None:
            self._program = frame_ctx.gpu_limited_access.frame_program(self._label)
        program = self._program
        extent = (frame.width, frame.height)
        if not self._is_declared_for(transform, frame.format, output_ring):
            self._declare(transform, frame.format, output_ring, extent)
        # Taken out first, so a slot its pool reuses is named last again.
        self._timestamps_ns_named.pop(frame.surface_id, None)
        self._timestamps_ns_named[frame.surface_id] = frame.timestamp_ns
        self._named_and_not_read = frame
        try:
            with program.frame() as this_frame:
                this_frame.set_extent(*extent)
                this_frame.import_frame(self._picture_imported, frame.surface_id)
        except Exception as failure:
            # Naming a picture the program cannot take again would fail every run. A frame dropped
            # at the frames-in-flight budget is no `Exception`, so its picture is named again.
            self._named_and_not_read = None
            if isinstance(failure, FrameProgramRefused):
                # A program the engine invalidated is refused every frame until it is declared again.
                self._declared_for = None
            raise
        named = frame.surface_id
        says_what_it_read = getattr(this_frame, "surface_id_read_by", None)
        read = named if says_what_it_read is None else says_what_it_read(self._picture_imported)
        if read is None:
            self._named_and_not_read = None
            raise RuntimeError("a frame that ran read no picture for its import")
        if read == named:
            self._named_and_not_read = None
        is_read_again = read != named and read == self._read_last
        self._read_last = read
        for earlier in list(self._timestamps_ns_named):
            if earlier == read:
                break
            del self._timestamps_ns_named[earlier]
        for completed in this_frame.gpu_times_of_completed_ticks:
            frame_ctx.report_timing(
                self.timing, sum(milliseconds for _, milliseconds in completed.gpu_time_of_each_pass)
            )
        return None if is_read_again else (program.exported(output_ring), self._timestamps_ns_named[read])

    def _is_declared_for(self, transform: RequestedOcioTransform, picture_format: str, output_ring: Any) -> bool:
        if self._declared_for is None:
            return False
        declared_transform, declared_format, declared_ring = self._declared_for
        return declared_transform is transform and declared_format == picture_format and declared_ring is output_ring

    def _declare(
        self, transform: RequestedOcioTransform, picture_format: str, output_ring: Any, extent: "tuple[int, int]"
    ) -> None:
        """Declare the program to draw a picture of `picture_format` through `transform` into
        `output_ring`. The transform's live values are declared as they are: nothing sets them."""
        self._declared_for = None
        with self._program.declare(extent=extent) as declaration:
            picture = declaration.imported("picture", "texture", picture_format, ["texture_binding"])
            declaration.draw(
                transform.kernel,
                **transform.draw_arguments(
                    picture, declaration.export_of_the_extent(output_ring), declaration.of_the_extent()
                ),
            )
        self._picture_imported = picture
        self._declared_for = (transform, picture_format, output_ring)

    def hand_on(self, output: Any, picture: Any, color: Any, timestamp_ns: int) -> None:
        """Write `picture` to `output` in `color`. Where `color` names a color space of the
        project's own config the runtime has no name for, the picture is handed on naming none,
        and that is warned about once for each such space."""
        try:
            output.write(TextureToWrite.of_texture(picture, color), timestamp_ns=timestamp_ns)
        except ValueError:
            if color.space not in self._unnamed:
                self._unnamed.add(color.space)
                log.warning(
                    f"{self._node_title} hands its picture on naming no color space: "
                    f"the runtime cannot name {color.space!r}"
                )
            output.write(TextureToWrite.of_texture(picture, ColorInfo()), timestamp_ns=timestamp_ns)
