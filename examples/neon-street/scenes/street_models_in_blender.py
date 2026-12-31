# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Poses the street's downloaded people, motorbike and cars with Blender, into
`DOWNLOADS/models.npz` and `textures/`.

    python street_models_in_blender.py DOWNLOADS

with the `bpy` package. DOWNLOADS/m holds each model's glTF file, `<id>.glb`, by the ids `CREDITS.md` lists.
`build_street.py` reads what this writes. Blender's Z is up; what is written is Y up, facing -Z, in meters.

Everyone is still bodies the street moves: a trunk, thighs, knees, shins and feet, each cut a little past
its joint, so no body bends while the street runs."""

from __future__ import annotations

import io
import json
import math
import re
import struct
import sys
from pathlib import Path

import bpy
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

HERE = Path(__file__).resolve().parent
KEPT: dict[str, np.ndarray] = {}
#: The bodies of a knee, by how much of its bend each turns with.
KNEES = (0.25, 0.5, 0.75)
X, Y, Z = np.eye(3)


def turn(axis, degrees):
    a = np.asarray(axis, "f8")
    a = a / np.linalg.norm(a)
    k = np.array([[0, -a[2], a[1]], [a[2], 0, -a[0]], [-a[1], a[0], 0]])
    r = math.radians(degrees)
    return np.eye(3) + math.sin(r) * k + (1 - math.cos(r)) * k @ k


def between(a, b):
    """The least turn that takes the way `a` to the way `b`."""
    a, b = a / np.linalg.norm(a), b / np.linalg.norm(b)
    axis, c = np.cross(a, b), float(a @ b)
    if np.linalg.norm(axis) < 1e-9:
        return np.eye(3)
    return turn(axis, math.degrees(math.atan2(np.linalg.norm(axis), c)))


# --------------------------------------------------------------------------- reading and writing


def opened(path: Path):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(path))
    bpy.context.view_layer.update()
    return {o.name: o for o in bpy.data.objects if o.type == "MESH"}


def named(called: dict[str, str], material):
    """What `called` has for the material whose name is one of its names, or starts with it."""
    return called.get(material) or next((to for name, to in called.items() if len(name) > 10 and material.startswith(name)), None)


def pictures(path: Path, called: dict[str, str], most=1024, recolor=None):
    """Writes the pictures of the materials `called` names, as `<name>_color.jpg` and so on."""
    raw = path.read_bytes()
    long = struct.unpack_from("<I", raw, 12)[0]
    gltf, data = json.loads(raw[20:20 + long]), raw[28 + long:]
    for held in gltf["materials"]:
        name = named(called, held["name"])
        if name is None:
            continue
        rough = held.get("pbrMetallicRoughness", {})
        for kind, slot in (("color", rough.get("baseColorTexture")), ("orm", rough.get("metallicRoughnessTexture")), ("normal", held.get("normalTexture")), ("glow", held.get("emissiveTexture"))):
            if slot is None:
                continue
            view = gltf["bufferViews"][gltf["images"][gltf["textures"][slot["index"]]["source"]]["bufferView"]]
            start = view.get("byteOffset", 0)
            it = Image.open(io.BytesIO(data[start:start + view["byteLength"]])).convert("RGB")
            it.thumbnail((most, most))
            it.save(HERE / "textures" / f"{name}_{kind}.jpg", quality=86)


def triangles(o, share=1.0):
    """What `o` looks like now: its corners' places, ways and places on its pictures, its faces, and each
    corner's vertex."""
    if share < 1.0:
        fewer = o.modifiers.new("fewer", "DECIMATE")
        fewer.ratio = share
        bpy.context.view_layer.update()
    it = o.evaluated_get(bpy.context.evaluated_depsgraph_get())
    m = it.to_mesh()
    m.calc_loop_triangles()
    place = np.array(o.matrix_world)
    count = len(m.loops)
    points = np.empty(len(m.vertices) * 3, "f4")
    m.vertices.foreach_get("co", points)
    points = points.reshape(-1, 3) @ place[:3, :3].T + place[:3, 3]
    ways = np.empty(count * 3, "f4")
    m.corner_normals.foreach_get("vector", ways)
    ways = ways.reshape(-1, 3) @ np.linalg.inv(place[:3, :3])
    ways /= np.maximum(np.linalg.norm(ways, axis=1, keepdims=True), 1e-9)
    st = np.zeros(count * 2, "f4")
    if m.uv_layers:
        m.uv_layers[0].data.foreach_get("uv", st)
    st = st.reshape(-1, 2)
    vertex = np.empty(count, "i4")
    m.loops.foreach_get("vertex_index", vertex)
    faces = np.empty(len(m.loop_triangles) * 3, "i4")
    m.loop_triangles.foreach_get("loops", faces)
    rows = np.concatenate([vertex[:, None], np.round(st * 8192), np.round(ways * 12)], 1).astype("i4")
    _, first, back = np.unique(rows, axis=0, return_index=True, return_inverse=True)
    vertex = vertex[first]
    return points[vertex], ways[first], st[first], back.reshape(-1)[faces].reshape(-1, 3).astype("i4"), vertex


def keep(name, look, points, ways, st, faces):
    """Adds a body of one look to the shape `name`, only the corners its faces use."""
    used, back = np.unique(faces, return_inverse=True)
    number = sum(k.startswith(f"{name}|{look}|") for k in KEPT) // 4
    for kind, held in (("points", points[used].astype("f4")), ("ways", ways[used].astype("f2")), ("st", st[used].astype("f4")), ("faces", back.reshape(-1, 3).astype("i4"))):
        KEPT[f"{name}|{look}|{number}|{kind}"] = held


def dyed(name, to, color, but=None):
    """Writes the pictures of `name` again as `to`, its dark gray cloth in `color`, but for the faces whose
    places on them are `but`."""
    held = np.asarray(Image.open(HERE / "textures" / f"{name}_color.jpg").convert("RGB")).astype("f4")
    gray = held.mean(2)
    plain = np.clip((26 - (held.max(2) - held.min(2))) / 12, 0, 1) * np.clip((110 - gray) / 30, 0, 1)
    if but is not None:
        kept = Image.new("L", (held.shape[1], held.shape[0]), 0)
        for face in but:
            ImageDraw.Draw(kept).polygon([(u % 1.0 * held.shape[1], (1.0 - v % 1.0) * held.shape[0]) for u, v in face], fill=255, outline=255)
        plain = plain * (np.asarray(kept) == 0)
    # Smooth, so that no speck of the cloth is dyed apart from what is around it.
    plain = np.asarray(Image.fromarray((plain * 255).astype("u1")).filter(ImageFilter.GaussianBlur(2))).astype("f4") / 255
    dye = gray[..., None] * np.asarray(color, "f4")
    Image.fromarray(np.clip(held + (dye - held) * plain[..., None], 0, 255).astype("u1")).save(HERE / "textures" / f"{to}_color.jpg", quality=86)


# --------------------------------------------------------------------------- people


class Person:
    """Someone's bodies, how much each corner follows each joint, and the joints, posed joint by joint."""

    def __init__(self, bodies, joints, parents):
        #: By look: points, ways, st, faces, and rows of how much each corner follows each joint.
        self.bodies, self.joints, self.parents = bodies, dict(joints), parents
        self.names = list(joints)
        self.placed = {j: np.eye(4) for j in joints}

    def below(self, joint):
        held = [joint]
        for each in self.names:
            if self.parents.get(each) in held and each not in held:
                held.append(each)
        return held

    def spin(self, joint, by):
        m = np.eye(4)
        m[:3, :3] = by
        m[:3, 3] = self.joints[joint] - by @ self.joints[joint]
        for each in self.below(joint):
            self.placed[each] = m @ self.placed[each]
            self.joints[each] = m[:3, :3] @ self.joints[each] + m[:3, 3]

    def shift(self, by):
        for each in self.names:
            self.placed[each][:3, 3] += by
            self.joints[each] = self.joints[each] + by

    def aim(self, joint, after, way):
        self.spin(joint, between(self.joints[after] - self.joints[joint], np.asarray(way, "f8")))

    def reach(self, upper, lower, end, to, towards):
        """Puts `end` at `to`, or as near as the limb is long, its middle joint bent `towards`."""
        a, to = self.joints[upper], np.asarray(to, "f8")
        first = np.linalg.norm(self.joints[lower] - a)
        second = np.linalg.norm(self.joints[end] - self.joints[lower])
        far = min(np.linalg.norm(to - a), (first + second) * 0.998)
        way = (to - a) / np.linalg.norm(to - a)
        side = np.asarray(towards, "f8")
        side = side - way * (side @ way)
        side /= np.linalg.norm(side)
        along = (first**2 - second**2 + far**2) / (2 * far)
        middle = a + way * along + side * math.sqrt(max(first**2 - along**2, 0))
        self.aim(upper, lower, middle - a)
        self.aim(lower, end, a + way * far - self.joints[lower])

    def posed(self):
        every = np.stack([self.placed[j] for j in self.names])
        for look, (points, ways, st, faces, follows) in self.bodies.items():
            m = np.tensordot(follows, every, 1)
            at = np.einsum("nij,nj->ni", m[:, :3, :3], points) + m[:, :3, 3]
            turned = np.einsum("nij,nj->ni", m[:, :3, :3], ways)
            turned /= np.maximum(np.linalg.norm(turned, axis=1, keepdims=True), 1e-9)
            yield look, at, turned, st, faces, follows

    def follow(self, follows, *joints):
        return follows[:, [self.names.index(j) for j in joints if j in self.names]].sum(1)

    def whole(self, name):
        for look, at, ways, st, faces, _ in self.posed():
            keep(name, look, at, ways, st, faces)

    def cut(self, name):
        """Writes the trunk, thighs, shins, feet and the bodies between them apart, each about its own joint."""
        for look, at, ways, st, faces, follows in self.posed():
            legs = [self.follow(follows, *(f"{s} {j}" for j in ("leg", "knee", "foot", "toes"))) for s in "lr"]
            inside = lambda held: faces[held[faces].mean(1) > 0.3]  # One corner is enough, so neighbors overlap.
            body = inside((legs[0] + legs[1] < 0.42).astype("f4"))
            if len(body):
                keep(f"{name}_body", look, at, ways, st, body)
            for s, mine in zip("lr", legs):
                of_mine = np.maximum(mine, 1e-6)
                shin = self.follow(follows, f"{s} knee", f"{s} foot", f"{s} toes") / of_mine
                foot = self.follow(follows, f"{s} foot", f"{s} toes") / of_mine
                parts = {"hip": ("leg", (mine > 0.18) & (mine < 0.82)), "thigh": ("leg", (mine > 0.6) & (shin < 0.24)), "shin": ("knee", (mine > 0.5) & (shin > 0.76) & (foot < 0.7)), "foot": ("foot", (mine > 0.5) & (foot > 0.3))}
                for i, share in enumerate(KNEES):
                    parts[f"knee{i}"] = ("knee", (mine > 0.5) & (np.abs(shin - share) < 0.2))
                for part, (joint, held) in parts.items():
                    those = inside(held.astype("f4"))
                    if len(those):
                        keep(f"{name}_{part}_{s}", look, at - self.joints[f"{s} {joint}"], ways, st, those)
        for s in "lr":
            for joint in ("leg", "knee", "foot"):
                KEPT[f"{name}@{s}_{joint}"] = np.asarray(self.joints[f"{s} {joint}"], "f4")


def legs_of(it: Person, look) -> np.ndarray:
    """The places on `look`'s pictures of the patches that reach below the knees: trousers and boots."""
    points, _, st, faces, _ = it.bodies[look]
    _, same = np.unique(np.round(np.concatenate([points, st], 1), 4), axis=0, return_inverse=True)
    same = same.reshape(-1)[faces]
    leads = np.arange(same.max() + 1)
    while True:
        least = leads[same].min(1)
        before = leads.copy()
        for corner in range(3):
            np.minimum.at(leads, same[:, corner], least)
        leads = leads[leads]
        if (leads == before).all():
            break
    low = np.unique(leads[same[points[faces][:, :, 1].min(1) < points[:, 1].min() + 0.4]])
    return st[faces[np.isin(leads[same[:, 0]], low)]]


def joined(bodies):
    """Each look's bodies as one."""
    held = {}
    for look, each in bodies.items():
        starts = np.cumsum([0] + [len(b[0]) for b in each])
        points, ways, st, follows = (np.concatenate([b[i] for b in each]) for i in (0, 1, 2, 4))
        held[look] = points, ways, st, np.concatenate([b[3] + s for b, s in zip(each, starts)]), follows
    return held


STREETWEAR = "019f4b3fd3c74ed0bc6c8dbe9cd50d51"
#: The three people of that model: what each wears, and where their joints' names start.
WEARS = {
    "hooded": (["Object_6", "Object_8", "Object_10", "Object_12", "Object_14", "CP_Glasses_CPP_0"], "hips_"),
    "masked": (["Object_18", "Object_16", "Object_20"], "hips001"),
    "plain": (["Object_22", "CP_Glasses002_CPP_0"], "hips002"),
}
SPINES = ("spine1", "spine2", "spine3")
FINGERS = ("thumb", "index", "middle", "ring", "pinky")


def streetwear(downloads: Path, which) -> Person:
    """One of the three, standing with their feet on the ground at the middle, 1.8 m tall."""
    meshes = opened(downloads / f"{STREETWEAR}.glb")
    rig = next(o for o in bpy.data.objects if o.type == "ARMATURE")
    names, start = WEARS[which]
    hips = next(b for b in rig.pose.bones if b.name.startswith(start))
    called: dict[str, str] = {}
    for bone in [hips, *hips.children_recursive]:
        plain = re.match(r"([lr] )?[a-z]+", bone.name).group(0)
        if plain == "spine" or plain.split(" ")[-1] in FINGERS:
            # Numbered from the joint nearest the body.
            above = called[bone.parent.name]
            plain += str(int(above[-1]) + 1) if above[:-1] == plain else "1"
        called[bone.name] = plain if plain not in called.values() else bone.name
    joints = {called[b.name]: np.array(rig.matrix_world @ b.head) for b in [hips, *hips.children_recursive]}
    parents = {called[b.name]: called[b.parent.name] for b in hips.children_recursive}
    size = 0.56
    middle = np.array([joints["hips"][0], joints["hips"][1], 0.0])
    put = lambda p: (p - middle) * size @ np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]])
    joints = {j: put(p) for j, p in joints.items()}
    bodies: dict[str, list] = {}
    for name in names:
        o = meshes[name]
        points, ways, st, faces, vertex = triangles(o)
        groups = {g.index: called.get(g.name) for g in o.vertex_groups}
        follows = np.zeros((len(o.data.vertices), len(joints)), "f4")
        order = {j: i for i, j in enumerate(joints)}
        for v in o.data.vertices:
            for g in v.groups:
                if groups[g.group] is not None:
                    follows[v.index, order[groups[g.group]]] += g.weight
        follows /= np.maximum(follows.sum(1, keepdims=True), 1e-6)
        look = "Streetwear" if o.data.materials[0].name.split(".")[0] == "material" else "StreetwearParts"
        bodies.setdefault(look, []).append((put(points), ways @ np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]]), st, faces, follows[vertex]))
    it = Person(joined(bodies), joints, parents)
    it.shift(np.array([0, -min(b[0][:, 1].min() for b in it.bodies.values()), 0]))
    return it


def standing(it: Person):
    """Legs straight down under the hips, feet ahead."""
    for s in "lr":
        it.aim(f"{s} leg", f"{s} knee", (0, -1, 0))
        it.aim(f"{s} knee", f"{s} foot", (0, -1, 0.02))
        way = it.joints[f"{s} toes"] - it.joints[f"{s} foot"]
        it.aim(f"{s} foot", f"{s} toes", (0.12 * np.sign(it.joints[f"{s} leg"][0]), way[1], -math.hypot(way[0], way[2])))
    lowest = min(at[:, 1].min() for _, at, *_ in it.posed())
    it.shift(np.array([0, -lowest, 0]))
    return it


def curled(it: Person, s, degrees, axis):
    for finger in FINGERS[1:]:
        for n in "123":
            if f"{s} {finger}{n}" in it.joints:
                it.spin(f"{s} {finger}{n}", turn(axis, degrees))


def side(it, s):
    return float(np.sign(it.joints[f"{s} leg"][0]))


def umbrella_arm(it: Person, s, hand):
    it.reach(f"{s} arm", f"{s} forearm", f"{s} hand", hand, (side(it, s) * 1.5, -0.8, 0.45))
    it.aim(f"{s} hand", f"{s} middle1", (-side(it, s) * 0.55, 0.25, -0.6))
    curled(it, s, 62 * -side(it, s), Y)


def hanging_arm(it: Person, s, ahead=0.0):
    hip = it.joints[f"{s} leg"]
    it.reach(f"{s} arm", f"{s} forearm", f"{s} hand", (hip[0] + side(it, s) * 0.17, hip[1] - 0.03, hip[2] - 0.06 - ahead), (side(it, s) * 0.3, 0, 1))
    it.aim(f"{s} hand", f"{s} middle1", (0, -1, -0.25))


# --------------------------------------------------------------------------- the motorbike

MOTORBIKE = "158b48d550144451a59731720f63650a"
BIKE_SIZE = 0.9


def motorbike(downloads: Path):
    meshes = opened(downloads / f"{MOTORBIKE}.glb")
    upright = turn(Y, -5.3)
    looks = {}
    for o in meshes.values():
        points, ways, st, faces, _ = triangles(o, 0.36)
        points, ways = points @ upright.T, ways @ upright.T
        # It is ridden, so its stand is not down.
        stand = (points[:, 2] < 0.25) & (np.abs(points[:, 1]) < 0.12) & (points[:, 0] > 0.115)
        faces = faces[~stand[faces].any(1)]
        name = "Bike" + re.search(r"(\d+)SG", o.data.materials[0].name).group(1)
        looks[o.data.materials[0].name] = name
        around = np.array([[-1, 0, 0], [0, 0, 1], [0, 1, 0]]).T
        keep("motorbike", name, points @ around * BIKE_SIZE, ways @ around, st, faces)
    lowest = min(v[:, 1].min() for k, v in KEPT.items() if k.startswith("motorbike|") and k.endswith("points"))
    for k, v in KEPT.items():
        if k.startswith("motorbike|") and k.endswith("points"):
            v[:, 1] -= lowest
    pictures(downloads / f"{MOTORBIKE}.glb", looks)


def rider(downloads: Path, which="hooded"):
    it = streetwear(downloads, which)
    standing(it)
    seat = np.array([0.0, 0.905, 0.235])
    middle = (it.joints["l leg"] + it.joints["r leg"]) / 2
    it.shift(seat - middle)
    it.spin("hips", turn(X, -26))
    it.shift(seat - (it.joints["l leg"] + it.joints["r leg"]) / 2)
    for spine, by in zip(SPINES, (-7, -9, -9)):
        it.spin(spine, turn(X, by))
    it.spin("neck", turn(X, 16))
    it.spin("head", turn(X, 20))
    for s in "lr":
        x = side(it, s)
        it.reach(f"{s} leg", f"{s} knee", f"{s} foot", (x * 0.205, 0.49, 0.36), (x * 0.45, 0.35, -1))
        it.aim(f"{s} foot", f"{s} toes", (x * 0.12, -0.42, -1))
        high, ahead = (0.955, -0.455) if x > 0 else (0.905, -0.375)  # Its bars are turned a little.
        it.reach(f"{s} arm", f"{s} forearm", f"{s} hand", (x * 0.262, high, ahead), (x * 1.0, -0.35, 0.35))
        it.aim(f"{s} hand", f"{s} middle1", (0, -0.22, -1))
        curled(it, s, -48, X)
    it.whole("rider")


#: Each car: its file, the way its front looks in it, how long it is, and what its materials are called here.
CARS = {
    "sportscar": ("b4301ff99d214d16a7a43708a5866bf0", 180, 4.6, {"Vehicle": "SportsCar"}),
    "sedan": ("da77a8c75ddd4d7a8391912ba35735b8", 0, 4.4, {"large_car_body_mat": "Sedan", "large_car_glass_mat": "CarGlass", "large_car_wheels_mat": "SedanWheels"}),
    "taxi": ("9e8f92a215784f3d8aaaaeab1bef54c4", 90, 4.9, {"Taxi_old_body": "Taxi", "UCB_BOTTOM": "TaxiBottom", "UCB_GLASS_CLEAN": "CarGlass", "RIMSTOCK_05": "TaxiWheels", "GEN4DR_INTERIOR": "TaxiInside", "Numberplates": "TaxiPlates"}),
    "flyer": ("738a78a4c9154614b90029bf8bb80d61", -90, 7.0, {"Molnia": "Flyer"}),
}


def cars(downloads: Path):
    for name, (file, facing, long, looks) in CARS.items():
        meshes = opened(downloads / f"{file}.glb")
        around = turn(Z, facing).T @ np.array([[-1, 0, 0], [0, 0, 1], [0, 1, 0]]).T
        held = []
        for o in meshes.values():
            look = named(looks, o.data.materials[0].name) if o.data.materials else None
            if look is not None:
                points, ways, st, faces, _ = triangles(o)
                held.append((look, points @ around, ways @ around, st, faces))
        low, high = np.min([h[1].min(0) for h in held], 0), np.max([h[1].max(0) for h in held], 0)
        middle = np.array([(low[0] + high[0]) / 2, low[1], (low[2] + high[2]) / 2])
        for look, points, *rest in held:
            keep(name, look, (points - middle) * long / (high - low)[2], *rest)
        pictures(downloads / f"{file}.glb", {k: v for k, v in looks.items() if v != "CarGlass"})


RUNNER = "bd161bb708a941f0b436c2e95eafc755"


def runner(downloads: Path):
    """Someone without joints of their own: their legs follow joints put where theirs are, and they wear the
    hat of the other model."""
    hat = opened(downloads / f"{STREETWEAR}.glb")["Object_10"]
    h_points, h_ways, h_st, h_faces, _ = triangles(hat)
    h_points = h_points * 0.56 @ np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]])
    low, high = h_points.min(0), h_points.max(0)
    meshes = opened(downloads / f"{RUNNER}.glb")
    around = np.array([[-1, 0, 0], [0, 0, 1], [0, 1, 0]]).T
    looks = {"Head1": "RunnerHead", "Mask1": "RunnerMask", "Chest2": "RunnerJacket", "Legs2": "RunnerLegs", "material": "RunnerEyes"}
    joints = {"hips": np.array([0, 0.98, 0.0]), **{f"{s} {j}": np.array([x * w, y, z]) for s, x in (("l", -1), ("r", 1)) for j, w, y, z in (("leg", 0.1, 0.93, 0.0), ("knee", 0.115, 0.52, -0.01), ("foot", 0.12, 0.12, 0.03), ("toes", 0.13, 0.03, -0.12))}}
    parents = {f"{s} {j}": p if p == "hips" else f"{s} {p}" for s in "lr" for j, p in (("leg", "hips"), ("knee", "leg"), ("foot", "knee"), ("toes", "foot"))}
    order, held = {j: i for i, j in enumerate(joints)}, {}
    step = lambda y, high, low: np.clip((high - y) / (high - low), 0, 1)
    for o in meshes.values():
        name = o.data.materials[0].name.split(".")[0]
        if name not in looks:
            continue
        points, ways, st, faces, _ = triangles(o)
        points, ways = points @ around, ways @ around
        follows = np.zeros((len(points), len(joints)), "f4")
        y = points[:, 1]
        on = step(y, 1.0, 0.86) if name == "Legs2" else np.zeros(len(y))
        shin, foot = step(y, 0.60, 0.44), step(y, 0.18, 0.09)
        follows[:, 0] = 1 - on
        for s, mine in (("l", points[:, 0] < 0), ("r", points[:, 0] >= 0)):
            for joint, share in (("leg", 1 - shin), ("knee", shin - foot), ("foot", foot)):
                follows[:, order[f"{s} {joint}"]] = on * share * mine
        held.setdefault(looks[name], []).append((points, ways, st, faces, follows))
    crown = np.concatenate([b[0] for b in held["RunnerHead"]])
    crown = crown[crown[:, 1] > crown[:, 1].max() - 0.12]
    size = 1.2 * (crown.max(0) - crown.min(0))[2] / (high - low)[2]
    at = (h_points - (low + high) / 2) * size + (crown.max(0) + crown.min(0)) / 2
    at[:, 1] += crown[:, 1].max() + 0.02 - at[:, 1].max()
    at[:, 2] -= 0.006
    follows = np.zeros((len(at), len(joints)), "f4")
    follows[:, 0] = 1
    held["StreetwearParts"] = [(at, h_ways @ np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]]), h_st, h_faces, follows)]
    pictures(downloads / f"{RUNNER}.glb", looks)
    it = Person(joined(held), joints, parents)
    it.shift(np.array([0, -min(b[0][:, 1].min() for b in it.bodies.values()), 0]))
    return it


SUITED = "e304748a4d704299bb1c37bb6f8cf40e"
#: The joints of that model by their names in it, each with an `l` or an `r` before it where it has a side.
SUITED_JOINTS = {"UpLeg": "leg", "Leg": "knee", "Foot": "foot", "ToeBase": "toes", "Shoulder": "shoulder", "Arm": "arm", "ForeArm": "forearm", "Hand": "hand",
                 "Hips": "hips", "Spine": "spine1", "Spine1": "spine2", "Spine2": "spine3", "Neck": "neck", "Head": "head"}  # fmt: skip


def suited(downloads: Path) -> Person:
    """Someone in a suit with lit seams, standing with their feet on the ground at the middle, 1.74 m tall."""
    meshes = opened(downloads / f"{SUITED}.glb")
    rig = next(o for o in bpy.data.objects if o.type == "ARMATURE")
    looks = {"Boots": "SuitBoots", "HeadHair": "SuitHead", "MainSuit": "Suit", "GadgetsnMetal": "SuitGadgets", "Eyes": "SuitEyes"}

    def of(bone):
        plain = bone.name.split(":")[-1].rsplit("_", 1)[0]
        s = next((s for way, s in (("Left", "l"), ("Right", "r")) if plain.startswith(way)), "")
        plain = plain.removeprefix("Left").removeprefix("Right")
        finger = re.fullmatch(r"Hand(Thumb|Index|Middle|Ring|Pinky)([1-3])", plain)
        called = finger.group(1).lower() + finger.group(2) if finger else SUITED_JOINTS.get(plain)
        return f"{s} {called}".strip() if called else None

    around = np.array([[-1, 0, 0], [0, 0, 1], [0, 1, 0]])
    follow, joints, parents = {}, {}, {}
    for bone in rig.pose.bones:
        above = bone
        while above is not None and of(above) is None:  # The face's own joints, which stay with the head.
            above = above.parent
        if above is not None:
            follow[bone.name] = of(above)
        if above is bone:
            joints[of(bone)] = np.array(rig.matrix_world @ bone.head) @ around
            if bone.parent and bone.parent.name in follow:
                parents[of(bone)] = follow[bone.parent.name]
    order, held = {j: i for i, j in enumerate(joints)}, {}
    for o in meshes.values():
        look = looks.get(o.data.materials[0].name.split(".")[0]) if o.data.materials else None
        if look is None:
            continue
        points, ways, st, faces, vertex = triangles(o)
        follows = np.zeros((len(o.data.vertices), len(joints)), "f4")
        groups = {g.index: follow.get(g.name) for g in o.vertex_groups}
        for v in o.data.vertices:
            for g in v.groups:
                if groups[g.group] is not None:
                    follows[v.index, order[groups[g.group]]] += g.weight
        follows /= np.maximum(follows.sum(1, keepdims=True), 1e-6)
        held.setdefault(look, []).append((points @ around, ways @ around, st, faces, follows[vertex]))
    every = np.concatenate([b[0] for each in held.values() for b in each])
    size, foot = 1.74 / np.ptp(every[:, 1]), np.array([joints["hips"][0], every[:, 1].min(), joints["hips"][2]])
    put = lambda p: (p - foot) * size
    held = {look: [(put(b[0]), *b[1:]) for b in each] for look, each in held.items()}
    pictures(downloads / f"{SUITED}.glb", looks)
    # Its seams are lit: the glow is what is bright and blue in its color, and again in pink.
    color = np.asarray(Image.open(HERE / "textures" / "Suit_color.jpg").convert("RGB")).astype("f4")
    lit = np.clip((color[..., 2] - color[..., 0] - 70) / 60, 0, 1)[..., None]
    for name, seams in (("Suit", (20, 190, 255)), ("SuitPink", (255, 40, 130))):
        Image.fromarray(np.uint8(lit * np.array(seams))).save(HERE / "textures" / f"{name}_glow.jpg", quality=88)
        Image.fromarray(np.uint8(color * (1 - lit) + lit * np.array(seams))).save(HERE / "textures" / f"{name}_color.jpg", quality=86)
    return Person(joined(held), {j: put(p) for j, p in joints.items()}, parents)


def main():
    downloads = Path(sys.argv[-1]) / "m"
    (HERE / "textures").mkdir(exist_ok=True)
    motorbike(downloads)
    rider(downloads)
    legs = []
    for which in WEARS:
        it = standing(streetwear(downloads, which))
        legs.append(legs_of(it, "Streetwear"))
        if which == "masked":
            hanging_arm(it, "l", 0.07)
            hanging_arm(it, "r", -0.03)
        else:
            s = "l" if which == "hooded" else "r"
            umbrella_arm(it, s, (side(it, s) * 0.23, 1.17, -0.25))
            KEPT[f"{which}@hand"] = np.asarray((side(it, s) * 0.22, 1.2, -0.3), "f4")
            hanging_arm(it, "r" if s == "l" else "l")
        it.cut(which)
    runner(downloads).cut("runner")
    it = standing(suited(downloads))
    umbrella_arm(it, "r", (side(it, "r") * 0.23, 1.13, -0.25))
    KEPT["suited@hand"] = np.asarray((side(it, "r") * 0.22, 1.16, -0.3), "f4")
    hanging_arm(it, "l")
    it.cut("suited")
    cars(downloads)
    pictures(downloads / f"{STREETWEAR}.glb", {"material": "Streetwear", "material_1": "StreetwearParts"})
    # The taxi's license plates, their letters and numbers painted over.
    plates = np.asarray(Image.open(HERE / "textures" / "TaxiPlates_color.jpg").convert("RGB")).copy()
    high, wide = plates.shape[0] / 12, plates.shape[1] / 6
    for row in range(12):
        for at in range(6):
            plate = plates[round(row * high) : round((row + 1) * high), round(at * wide) : round((at + 1) * wide)]
            plate[2:-2, 2:-2] = np.median(plate.reshape(-1, 3), axis=0)
    Image.fromarray(plates).save(HERE / "textures" / "TaxiPlates_color.jpg", quality=86)
    dyed("Streetwear", "StreetwearRed", (3.4, 0.7, 0.6), np.concatenate(legs))
    dyed("Streetwear", "StreetwearSand", (4.2, 3.3, 2.2), np.concatenate(legs))
    dyed("Streetwear", "StreetwearTeal", (0.6, 2.0, 2.3), np.concatenate(legs))
    dyed("Streetwear", "StreetwearRider", (2.0, 1.95, 2.0))
    dyed("RunnerJacket", "RunnerJacketYellow", (4.4, 2.9, 0.5))
    np.savez_compressed(downloads.parent / "models.npz", **KEPT)


if __name__ == "__main__":
    main()
