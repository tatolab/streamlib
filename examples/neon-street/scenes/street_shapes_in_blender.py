# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Makes the street's soft and crushed shapes with Blender's modifiers and cloth, into `shapes.npz`.

    blender --background --python street_shapes_in_blender.py -- shapes.npz

or `python street_shapes_in_blender.py shapes.npz` with the `bpy` package. `build_street.py` reads the
file. Blender's Z is up; what is written is Y up, facing +Z."""

from __future__ import annotations

import math
import random
import sys

import bpy
import numpy as np

SHAPES: dict[str, np.ndarray] = {}


def new(name, vertices, faces, uvs):
    held = bpy.data.meshes.new(name)
    held.from_pydata(vertices, [], faces)
    layer = held.uv_layers.new(name="st")
    for loop in held.loops:
        layer.data[loop.index].uv = uvs[loop.vertex_index]
    it = bpy.data.objects.new(name, held)
    bpy.context.collection.objects.link(it)
    return it


def grid(name, wide, high, across, up, place, keep=lambda u, v: True):
    """A sheet of `across` by `up` faces, its points put by `place(u, v)`, cut to the faces `keep` keeps."""
    vertices = [place(i / across, j / up) for j in range(up + 1) for i in range(across + 1)]
    faces = [(j * (across + 1) + i, j * (across + 1) + i + 1, (j + 1) * (across + 1) + i + 1, (j + 1) * (across + 1) + i)
             for j in range(up) for i in range(across) if keep((i + 0.5) / across, (j + 0.5) / up)]
    used = sorted({v for f in faces for v in f})
    at = {v: i for i, v in enumerate(used)}
    uvs = [((v % (across + 1)) / across, (v // (across + 1)) / up) for v in used]
    return new(name, [vertices[v] for v in used], [tuple(at[v] for v in f) for f in faces], uvs)


def displaced(it, strength, size, kind="CLOUDS", direction="NORMAL"):
    picture = bpy.data.textures.new(it.name, kind)
    picture.noise_scale = size
    changed = it.modifiers.new("Displace", "DISPLACE")
    changed.texture, changed.strength, changed.direction, changed.mid_level = picture, strength, direction, 0.5
    changed.texture_coords = "GLOBAL"
    return it


def bent(it, kind, angle, axis="Z"):
    changed = it.modifiers.new("Bend", "SIMPLE_DEFORM")
    changed.deform_method, changed.angle, changed.deform_axis = kind, angle, axis
    return it


def decimated(it, share):
    it.modifiers.new("Decimate", "DECIMATE").ratio = share
    return it


def kept(name, *objects, flat=False):
    """Keeps `objects` as their modifiers leave them, as one shape."""
    rows = []
    seen = bpy.context.evaluated_depsgraph_get()
    seen.update()
    for it in objects:
        held = it.evaluated_get(seen)
        made = held.to_mesh()
        made.calc_loop_triangles()
        # Where it stands only chooses its noise.
        turn = held.matrix_world.copy()
        turn.translation.x = turn.translation.y = 0
        layer = made.uv_layers[0].data
        for triangle in made.loop_triangles:
            for loop, corner in zip(triangle.loops, triangle.vertices):
                at = turn @ made.vertices[corner].co
                up = (turn.to_3x3() @ (triangle.normal if flat else made.vertices[corner].normal)).normalized()
                uv = layer[loop].uv
                rows.append((at.x, at.z, -at.y, up.x, up.z, -up.y, uv.x, uv.y))
        held.to_mesh_clear()
    # Corners that are the same are written once.
    corners, places = np.unique(np.round(np.array(rows, "f4"), 5), axis=0, return_inverse=True)
    SHAPES[f"{name}/corners"], SHAPES[f"{name}/triangles"] = corners, places.reshape(-1, 3).astype("i4")
    print(name, len(places) // 3)
    for it in objects:
        bpy.data.objects.remove(it, do_unlink=True)


def hung(name, wide, high, keep, frames, wind, pinned, across=22, stand_in=None):
    """A cloth hung by the corners `pinned` names, as Blender's cloth leaves it after `frames`."""
    up = max(6, round(across * high / wide))
    it = grid(name, wide, high, across, up, lambda u, v: ((u - 0.5) * wide, 0.03 * math.sin(9 * u), (v - 1) * high), keep)
    group = it.vertex_groups.new(name="pinned")
    group.add([v.index for v in it.data.vertices if pinned(v.co.x / wide + 0.5, v.co.z / high + 1)], 1.0, "ADD")
    cloth = it.modifiers.new("Cloth", "CLOTH")
    cloth.settings.vertex_group_mass = "pinned"
    cloth.settings.quality = 6
    cloth.settings.tension_stiffness = 12
    cloth.settings.bending_stiffness = 0.15
    cloth.point_cache.frame_end = frames
    bpy.ops.object.effector_add(type="WIND", location=(0.4, 2, -high / 2), rotation=(math.radians(80), 0, 0.3))
    blowing = bpy.context.object
    blowing.field.strength, blowing.field.noise = wind, 2.0
    for frame in range(1, frames + 1):
        bpy.context.scene.frame_set(frame)
    kept(name, it)
    bpy.data.objects.remove(blowing, do_unlink=True)
    bpy.context.scene.frame_set(1)


def draped(name, wide, long, boxes, frames=45, across=34):
    """A sheet dropped over `boxes`, each a center and half sides, and the floor."""
    stands = []
    for center, half in [*boxes, ((0, 0, -0.5), (3, 3, 0.5))]:
        bpy.ops.mesh.primitive_cube_add(size=2, location=center, scale=half)
        stands.append(bpy.context.object)
        stands[-1].modifiers.new("Collision", "COLLISION")
        stands[-1].collision.thickness_outer = 0.012
    top = max(c[2] + h[2] for c, h in boxes) + 0.05
    it = grid(name, wide, long, across, round(across * long / wide), lambda u, v: ((u - 0.5) * wide, (v - 0.5) * long, top))
    cloth = it.modifiers.new("Cloth", "CLOTH")
    cloth.settings.quality, cloth.settings.bending_stiffness = 8, 0.6
    cloth.collision_settings.distance_min = 0.01
    cloth.point_cache.frame_end = frames
    for frame in range(1, frames + 1):
        bpy.context.scene.frame_set(frame)
    kept(name, it)
    for each in stands:
        bpy.data.objects.remove(each, do_unlink=True)
    bpy.context.scene.frame_set(1)


def turned_around(name, outline, sides):
    """A shape turned around Z from `outline`, its radius and height at each step."""
    n = len(outline)
    vertices = [(r * math.cos(2 * math.pi * i / sides), r * math.sin(2 * math.pi * i / sides), z) for r, z in outline for i in range(sides + 1)]
    faces = [(j * (sides + 1) + i, j * (sides + 1) + i + 1, (j + 1) * (sides + 1) + i + 1, (j + 1) * (sides + 1) + i) for j in range(n - 1) for i in range(sides)]
    return new(name, vertices, faces, [(i / sides, j / (n - 1)) for j in range(n) for i in range(sides + 1)])


def litter():
    for i, (wide, high) in enumerate(((0.21, 0.29), (0.26, 0.38), (0.15, 0.2))):
        it = grid("paper", wide, high, 14, 18, lambda u, v: ((u - 0.5) * wide, (v - 0.5) * high, 0.0))
        displaced(it, 0.05, 0.10)
        displaced(it, 0.02, 0.035)
        it.location = (3 * i, 0, 0.018)
        kept(f"paper{i}", bent(it, "BEND", 0.5 - 0.6 * i, "Y"))
    for i in range(2):
        bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=4, radius=0.045, location=(2 * i, 5, 0.035))
        it = bpy.context.object
        displaced(it, 0.05, 0.03, "VORONOI")
        kept(f"crumpled{i}", decimated(it, 0.35), flat=True)
    can = [(0.0, 0), (0.024, 0.0), (0.032, 0.008), *((0.033, 0.012 + 0.0095 * k) for k in range(11)), (0.026, 0.121), (0.026, 0.119), (0.0, 0.118)]
    kept("can", turned_around("can", can, 14))
    crushed = displaced(turned_around("crushed", can, 18), 0.022, 0.028)
    crushed.scale = (1.15, 0.72, 0.8)
    kept("can_crushed", bent(crushed, "TWIST", 0.7))
    cup = [(0.0, 0.002), (0.03, 0.0), (0.045, 0.095), (0.048, 0.097), (0.046, 0.094), (0.031, 0.01), (0, 0.01)]
    kept("cup", turned_around("cup", cup, 16))
    bottle = [(0.0, 0), (0.03, 0.0), (0.034, 0.01), (0.034, 0.14), (0.027, 0.17), (0.013, 0.2), (0.013, 0.222), (0, 0.222)]
    kept("bottle", turned_around("bottle", bottle, 14))


def cloths():
    ends = lambda u, v: v > 0.985 and (u < 0.06 or u > 0.94 or abs(u - 0.5) < 0.05)
    hung("towel", 0.55, 0.95, lambda u, v: True, 34, 160, ends, 16)
    hung("sheet", 1.25, 1.0, lambda u, v: True, 34, 220, ends, 26)
    shirt = lambda u, v: abs(u - 0.5) < 0.29 or v > 0.68
    hung("shirt", 0.95, 0.78, shirt, 34, 200, lambda u, v: v > 0.985 and abs(abs(u - 0.5) - 0.2) < 0.06, 20)
    trousers = lambda u, v: v > 0.72 or abs(u - 0.5) > 0.07
    hung("trousers", 0.46, 1.0, trousers, 34, 160, ends, 14)
    # A shop's curtain in strips, as noodle bars hang over their doors.
    strips = lambda u, v: v > 0.9 or (u * 4) % 1 > 0.05
    hung("curtain", 2.2, 0.62, strips, 24, 25, lambda u, v: v > 0.985, 40)
    draped("tarp", 2.0, 1.7, (((-0.35, 0, 0.35), (0.36, 0.3, 0.35)), ((0.42, 0.05, 0.24), (0.3, 0.32, 0.24)), ((-0.3, 0.05, 0.8), (0.22, 0.2, 0.12))))


def awnings():
    for i in range(2):
        def place(u, v):
            # The roof of it falls to the front, whose edge hangs down.
            out = min(v / 0.86, 1.0)
            down = max(v - 0.86, 0) / 0.14
            sag = 0.05 * math.sin(math.pi * out) * abs(math.sin(math.pi * u * 4)) ** 0.5
            return ((u - 0.5) * 3.2, -1.15 * out, -0.42 * out - sag - down * (0.2 + 0.03 * abs(math.sin(u * math.pi * 12))))

        it = displaced(grid("awning", 3.2, 1.3, 48, 18, place), 0.05, 0.4)
        it.location.x = 10 * i
        kept(f"awning{i}", it)


def plants():
    """Leaves set around a stem by the golden angle, and bent by their weight."""
    for i, (leaves, long, wide, droop, high) in enumerate(((46, 0.24, 0.05, 1.0, 0.34), (64, 0.34, 0.022, 1.9, 0.12), (54, 0.13, 0.075, 0.5, 0.62))):
        rng = random.Random(i)
        vertices, faces, uvs = [], [], []
        for leaf in range(leaves):
            around, up = leaf * 2.39996, high * (leaf / leaves) ** 0.8
            rise, reach = rng.uniform(0.5, 1.25), long * rng.uniform(0.6, 1.15)
            start, shade = len(vertices), rng.random()
            for step in range(5):
                s = step / 4
                r, z = 0.02 + reach * s * math.cos(rise) + 0.02, up + reach * (s * math.sin(rise) - droop * s * s * 0.55)
                half = wide * math.sin(math.pi * min(s * 0.92 + 0.08, 1)) ** 0.7
                for side in (-1, 0, 1):
                    vertices.append((r * math.cos(around) - side * half * math.sin(around), r * math.sin(around) + side * half * math.cos(around), z + abs(side) * half * 0.35))
                    uvs.append((0.5 + side * 0.45, 0.02 + 0.2 * (int(shade * 5) + s * 0.9)))
            for step in range(4):
                for side in (0, 1):
                    a = start + step * 3 + side
                    faces.append((a, a + 1, a + 4, a + 3))
        kept(f"plant{i}", new("plant", vertices, faces, uvs))


if __name__ == "__main__":
    bpy.ops.wm.read_factory_settings(use_empty=True)
    litter()
    plants()
    awnings()
    cloths()
    np.savez_compressed(sys.argv[-1], **SHAPES)
