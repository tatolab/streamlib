# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The color space `render_reference_pictures.py` has Blender read each image's color in: the one
USD reads it in."""

from pathlib import Path

import bpy
from pxr import Usd, UsdShade

#: The images of floats, whose color USD reads as linear where a texture names no color space.
FLOAT_IMAGES = (".exr", ".hdr")


def color_spaces_colors_are_read_in(stage):
    """The Blender color space of each image file whose color a `UsdUVTexture` hands on, by the
    file's path, and the files two of them read in different ones. A read of the alpha alone says
    nothing of the color. One that names no space, or `auto`, reads an image of floats as linear,
    and any other is left to the import."""
    spaces, read_two_ways = {}, set()
    for prim in stage.Traverse(Usd.TraverseInstanceProxies()):
        shader = UsdShade.Shader(prim)
        if not shader or shader.GetIdAttr().Get() != "UsdUVTexture":
            continue
        file = shader.GetInput("file")
        resolved = resolved_path_of(file) if file else ""
        if not resolved or outputs_read_of(shader) <= {"a"}:
            continue
        source = shader.GetInput("sourceColorSpace")
        named = source.Get() if source else None
        space = {"sRGB": "sRGB", "raw": "Non-Color"}.get(named)
        if space is None and Path(resolved).suffix.lower() in FLOAT_IMAGES:
            space = "Non-Color"
        if space is None:
            continue
        path = str(Path(resolved).resolve())
        if spaces.setdefault(path, space) != space:
            read_two_ways.add(path)
    return spaces, read_two_ways


def resolved_path_of(file):
    """The path of the image the input `file` names, as Blender names it, or an empty one where
    there is none. USD resolves the path of a set of tiles, `<UDIM>` standing for each one's
    number, only when asked for one."""
    texture = file.Get()
    if texture is None:
        return ""
    if texture.resolvedPath or not UsdShade.UdimUtils.IsUdimIdentifier(texture.path):
        return texture.resolvedPath
    authored_in = file.GetAttr().GetPropertyStack(Usd.TimeCode.Default())[0].layer
    return UsdShade.UdimUtils.ResolveUdimPath(texture.path, authored_in)


def outputs_read_of(shader):
    """The names of `shader`'s outputs that another shader of its material is connected to."""
    read = set()
    material = shader.GetPrim().GetParent()
    while material and not material.IsA(UsdShade.Material):
        material = material.GetParent()
    if not material:
        return read
    for prim in Usd.PrimRange(material, Usd.TraverseInstanceProxies()):
        for attribute in prim.GetAttributes():
            for connection in attribute.GetConnections():
                if connection.GetPrimPath() == shader.GetPath():
                    read.add(connection.name.removeprefix("outputs:"))
    return read


def read_the_colors_in_their_own_space(stage, notes):
    """Read each image's color in the space the shader handing it on names. Blender holds one
    color space for an image, and the import leaves a file read once for its color, as `sRGB`,
    and once for its alpha, as `raw`, in one of the two, and reads an OpenEXR color that names no
    space as `sRGB`. Blender reads an alpha as it is in either."""
    spaces, read_two_ways = color_spaces_colors_are_read_in(stage)
    set_right = []
    for image in bpy.data.images:
        if not image.filepath:
            continue
        path = str(Path(bpy.path.abspath(image.filepath)).resolve())
        space = spaces.get(path)
        if space is None or path in read_two_ways or image.colorspace_settings.name == space:
            continue
        set_right.append(Path(path).name)
        image.colorspace_settings.name = space
    notes.append(
        f"{len(set_right)} images the import read in another color space are read in the one their "
        f"color's shader names: {sorted(set_right)}"
    )
    if read_two_ways:
        names = sorted(Path(path).name for path in read_two_ways)
        notes.append(f"left as imported, their color read in two color spaces: {names}")
