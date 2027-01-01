# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Writes `glass_signs.glb`: three pierced discs of cast glass on a rod, which the comp hangs over a pavement.

    python glass_signs.py

It needs `numpy` and `Pillow`. Meters, Y up; the rod runs along Z through the origin and the discs hang below it,
facing X. Waves are cast into the glass: a picture of its thickness, tiled over each disc by a texture transform,
makes the thin lines pale and the thick ones deep in color. The holes are cut by the alpha of the disc's color, and
its rim's lights are read by a second set of coordinates, which run around the disc."""

from __future__ import annotations

import hashlib
import io
import json
import math
import struct
import uuid
from pathlib import Path

import numpy as np
from PIL import Image

OUT = Path(__file__).parent / "props" / "made" / "glass_signs.glb"
RADIUS, HALF_THICKNESS = 0.42, 0.035
#: How many waves go across a disc.
WAVES = 5.0
#: Each disc's place along the rod, and the color that is left of white light after `COLORED_WITHIN` meters of glass.
DISCS = (("AmberGlass", 1.1, (1.0, 0.42, 0.06)), ("JadeGlass", 0.0, (0.08, 0.85, 0.5)), ("RoseGlass", -1.1, (1.0, 0.12, 0.36)))
COLORED_WITHIN = 0.05
THICKEST = 0.13
FLOAT, UNSIGNED = 5126, 5125


def waves(size=256):
    """The height of overlapping round waves, 0 to 1, which tiles."""
    down, across = (np.mgrid[:size, :size] + 0.5) / size
    height = np.zeros((size, size))
    # Each row of scales covers the lower part of the row above it, half a scale across.
    for row in range(-1, 6):
        x = (across + 0.5 * (row % 2) + 0.5) % 1.0 - 0.5
        gone = np.hypot(x, down - (row + 1) * 0.25) / 0.5
        height = np.where(gone < 1.0, 0.5 + 0.5 * np.cos(gone * math.pi * 6), height)
    return height


def pictures():
    height = waves()
    thickness = np.zeros((*height.shape, 3))
    thickness[..., 1] = 0.12 + 0.88 * height
    down, across = (np.roll(height, -1, axis) - np.roll(height, 1, axis) for axis in (0, 1))
    normal = np.stack([-across * 2.0, down * 2.0, np.ones_like(height)], -1)
    normal = 0.5 + 0.5 * normal / np.linalg.norm(normal, axis=-1, keepdims=True)

    y, x = (np.mgrid[:512, :512] + 0.5) / 256 - 1
    far, around = np.hypot(x, y), np.arctan2(y, x)
    petals = np.abs(far - 0.47) < 0.17 * np.sqrt(np.clip(np.cos(5 * around), 0, 1))
    color = np.ones((512, 512, 4))
    color[..., 3] = ~(petals | (far < 0.12))

    # Around the disc by how far from its middle: a line of light by its rim, broken into dashes.
    out, turn = (np.arange(128) + 0.5) / 128, (np.arange(1024) + 0.5) / 1024
    lit = np.exp(-(((out - 0.86) / 0.035) ** 2))[:, None] * (np.abs((turn * 12) % 1 - 0.5) < 0.36)
    return {"color": color, "thickness": thickness, "normal": normal, "rim": np.repeat(lit[..., None], 3, -1)}


def disc(rings=12, sides=64):
    """A lens facing X, each vertex with its place on the disc and then its turn around it and how far out it is."""
    at, facing, on, around, corners = [], [], [], [], []
    for side in (1, -1):
        first = len(at)
        for ring in range(rings + 1):
            out = math.sin(ring / rings * math.pi / 2)
            thick = math.sqrt(max(0.0, 1 - out * out))
            for step in range(sides + 1):
                a = 2 * math.pi * step / sides
                y, z = out * math.sin(a), -out * math.cos(a)
                at.append((side * HALF_THICKNESS * thick, RADIUS * y, RADIUS * z))
                facing.append(np.array((side * thick / HALF_THICKNESS, y / RADIUS, z / RADIUS)))
                on.append((0.5 - z / 2, 0.5 - y / 2))
                around.append((step / sides, out))
        for ring in range(rings):
            for step in range(sides):
                a = first + ring * (sides + 1) + step
                b = a + sides + 1
                triangles = ((a, b, b + 1), (a, b + 1, a + 1)) if ring else ((a, b, b + 1),)
                corners += [corner for triangle in triangles for corner in triangle[::side]]
    return at, facing / np.linalg.norm(facing, axis=1, keepdims=True), (on, around), corners


def rods(sides=10):
    """The rod the discs hang from and the two hangers of each."""
    at, facing, corners = [], [], []
    hangers = [((0, 0, z + side * 0.16), (0, -0.215, z + side * 0.16)) for _, z, _ in DISCS for side in (1, -1)]
    for radius, (start, end) in [(0.018, ((0, 0, -1.7), (0, 0, 1.7))), *((0.006, hanger) for hanger in hangers)]:
        start, end = np.array(start, "f8"), np.array(end, "f8")
        along = (end - start) / np.linalg.norm(end - start)
        across = np.array((1.0, 0.0, 0.0))
        over = np.cross(along, across)
        first = len(at)
        for step in range(sides):
            a = 2 * math.pi * step / sides
            out = math.cos(a) * across + math.sin(a) * over
            at += [start + radius * out, end + radius * out]
            facing += [out, out]
        for step in range(sides):
            a, b = first + 2 * step, first + 2 * ((step + 1) % sides)
            corners += [a, b, b + 1, a, b + 1, a + 1]
    return at, facing, (), corners


class Binary:
    """The file's one buffer, with the views and accessors into it."""

    def __init__(self):
        self.data, self.views, self.accessors = b"", [], []

    def view(self, held: bytes) -> int:
        self.views.append({"buffer": 0, "byteOffset": len(self.data), "byteLength": len(held)})
        self.data += held + bytes(-len(held) % 4)
        return len(self.views) - 1

    def accessor(self, values, kind: str, component=FLOAT) -> int:
        values = np.asarray(values, "<u4" if component == UNSIGNED else "<f4")
        accessor = {"bufferView": self.view(values.tobytes()), "componentType": component, "count": len(values), "type": kind}
        if kind == "VEC3":
            accessor |= {"min": values.min(0).tolist(), "max": values.max(0).tolist()}
        self.accessors.append(accessor)
        return len(self.accessors) - 1

    def primitive(self, at, facing, sets, corners) -> dict:
        attributes = {"POSITION": self.accessor(at, "VEC3"), "NORMAL": self.accessor(facing, "VEC3")}
        attributes |= {f"TEXCOORD_{i}": self.accessor(held, "VEC2") for i, held in enumerate(sets)}
        return {"attributes": attributes, "indices": self.accessor(corners, "SCALAR", UNSIGNED)}


def glass(color) -> dict:
    tiled = {"extensions": {"KHR_texture_transform": {"scale": [WAVES, WAVES]}}}
    return {
        "alphaMode": "MASK",
        "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0.0, "roughnessFactor": 0.04},
        "normalTexture": {"index": 2, **tiled},
        "emissiveTexture": {"index": 3, "texCoord": 1},
        "emissiveFactor": list(color),
        "extensions": {
            "KHR_materials_emissive_strength": {"emissiveStrength": 3.0},
            "KHR_materials_transmission": {"transmissionFactor": 1.0},
            "KHR_materials_ior": {"ior": 1.5},
            "KHR_materials_volume": {
                "thicknessFactor": THICKEST,
                "thicknessTexture": {"index": 1, **tiled},
                "attenuationColor": list(color),
                "attenuationDistance": COLORED_WITHIN,
            },
        },
    }


def build():
    binary = Binary()
    lens, held_up = binary.primitive(*disc()), binary.primitive(*rods())
    materials = [{"name": name, **glass(color)} for name, _, color in DISCS]
    materials.append({"name": "Rod", "pbrMetallicRoughness": {"baseColorFactor": [0.035, 0.037, 0.042, 1.0], "metallicFactor": 0.85, "roughnessFactor": 0.38}})
    meshes = [{"name": name, "primitives": [{**lens, "material": i}]} for i, (name, _, _) in enumerate(DISCS)]
    meshes.append({"name": "Rod", "primitives": [{**held_up, "material": len(DISCS)}]})
    nodes = [{"name": name, "mesh": i, "translation": [0.0, -0.6, z]} for i, (name, z, _) in enumerate(DISCS)]
    nodes.append({"name": "Rod", "mesh": len(DISCS)})
    images = []
    for name, picture in pictures().items():
        png = io.BytesIO()
        Image.fromarray(np.uint8(np.round(np.clip(picture, 0, 1) * 255))).save(png, "PNG", optimize=True)
        images.append({"name": name, "bufferView": binary.view(png.getvalue()), "mimeType": "image/png"})
    extensions = ["KHR_materials_emissive_strength", "KHR_materials_ior", "KHR_materials_transmission", "KHR_materials_volume", "KHR_texture_transform"]
    gltf = {
        "asset": {"version": "2.0", "generator": "glass_signs.py"},
        "extensionsUsed": extensions,
        "scene": 0,
        "scenes": [{"nodes": list(range(len(nodes)))}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "textures": [{"source": i, "sampler": 0} for i in range(len(images))],
        "samplers": [{"wrapS": 10497, "wrapT": 10497}],
        "images": images,
        "accessors": binary.accessors,
        "bufferViews": binary.views,
        "buffers": [{"byteLength": len(binary.data)}],
    }
    words = json.dumps(gltf, separators=(",", ":")).encode()
    words += b" " * (-len(words) % 4)
    file = struct.pack("<4sII", b"glTF", 2, 28 + len(words) + len(binary.data))
    file += struct.pack("<I4s", len(words), b"JSON") + words + struct.pack("<I4s", len(binary.data), b"BIN\0") + binary.data
    OUT.write_bytes(file)
    beside = {
        "asset": str(uuid.uuid5(uuid.NAMESPACE_URL, "neon-street/glass_signs.glb")),
        "content_byte_len": len(file),
        "content_sha256": hashlib.sha256(file).hexdigest(),
        "import_settings": {},
        "kind": "scene",
    }
    OUT.with_name(OUT.name + ".asset.json").write_text(json.dumps(beside, indent=2) + "\n")


if __name__ == "__main__":
    build()
