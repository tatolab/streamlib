# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Poses the street's downloaded people, motorbike and cars with Blender, into
`DOWNLOADS/models.npz` and `textures/`.

    python street_models_in_blender.py DOWNLOADS

with the `bpy` package. DOWNLOADS/m holds each model's glTF file, `<id>.glb`, by the ids `CREDITS.md` lists.
`build_street.py` reads what this writes. Blender's Z is up; what is written is Y up, facing -Z, in meters.

Everyone is one body on their own joints, which the street bends as they walk; `DOWNLOADS/walks` holds the
recordings of the walks, BVH files that `CREDITS.md` lists."""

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
from mathutils.kdtree import KDTree
from PIL import Image, ImageDraw, ImageFilter
from street_ride import LOOKS, SECONDS, eased, felt, lean, pace, steered
from street_walks import FOLLOWS, Recording, Walk, walked

HERE = Path(__file__).resolve().parent
KEPT: dict[str, np.ndarray] = {}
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


def keep(name, look, points, ways, st, faces, joints=None, shares=None):
    """Adds a body of one look to the shape `name`, only the corners its faces use, with the joints each
    corner follows where it has any."""
    used, back = np.unique(faces, return_inverse=True)
    number = sum(k.startswith(f"{name}|{look}|") and k.endswith("|points") for k in KEPT)
    kinds = [("points", points[used].astype("f4")), ("ways", ways[used].astype("f2")), ("st", st[used].astype("f4")), ("faces", back.reshape(-1, 3).astype("i4"))]
    if joints is not None:
        kinds += [("joints", joints[used]), ("shares", shares[used].astype("f4"))]
    for kind, held in kinds:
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

    def rigged(self, name):
        """Writes everyone's bodies as they are posed, with the joints that walk and how much each corner
        follows them: a finger's corners follow its hand."""
        kept = [j for j in self.names if j.split(" ")[-1] in (*FOLLOWS, "hand")]
        leads = {}
        for joint in self.names:
            lead = joint
            while lead not in kept:
                lead = self.parents[lead]
            leads[joint] = kept.index(lead)
        for look, at, ways, st, faces, follows in self.posed():
            of_kept = np.zeros((len(at), len(kept)), "f4")
            for i, joint in enumerate(self.names):
                of_kept[:, leads[joint]] += follows[:, i]
            most = np.argsort(-of_kept, axis=1)[:, :4]
            shares = np.take_along_axis(of_kept, most, 1)
            keep(name, look, at, ways, st, faces, most.astype("i4"), shares / shares.sum(1, keepdims=True))
        parents = [leads[self.parents[j]] if j in self.parents else -1 for j in kept]
        KEPT[f"{name}@joints"] = np.array(kept)
        KEPT[f"{name}@places"] = np.array([self.joints[j] for j in kept])
        KEPT[f"{name}@parents"] = np.array(parents)
        return {j: self.joints[j] for j in kept}, {j: kept[p] for j, p in zip(kept, parents) if p >= 0}


def pieces_of(faces) -> np.ndarray:
    """The connected piece each of `faces` is of, by the least corner in it."""
    leads = np.arange(faces.max() + 1)
    while True:
        least = leads[faces].min(1)
        before = leads.copy()
        for corner in range(3):
            np.minimum.at(leads, faces[:, corner], least)
        leads = leads[leads]
        if (leads == before).all():
            return leads[faces[:, 0]]


def legs_of(it: Person, look) -> np.ndarray:
    """The places on `look`'s pictures of the patches that reach below the knees: trousers and boots."""
    points, _, st, faces, _ = it.bodies[look]
    _, same = np.unique(np.round(np.concatenate([points, st], 1), 4), axis=0, return_inverse=True)
    same = same.reshape(-1)[faces]
    pieces = pieces_of(same)
    low = np.unique(pieces[points[faces][:, :, 1].min(1) < points[:, 1].min() + 0.4])
    return st[faces[np.isin(pieces, low)]]


def near_to(points, whose, count):
    """The `count` nearest of the corners `whose` to each of `points`, as rows of which and how far."""
    tree = KDTree(len(whose))
    for i, at in enumerate(whose):
        tree.insert(at, i)
    tree.balance()
    found = [[(which, away) for _, which, away in tree.find_n(at, count)] for at in points]
    return np.array(found)[:, :, 0].astype("i4"), np.array(found)[:, :, 1]


def joined(bodies):
    """Each look's bodies as one. What follows no joint, as someone's glasses, follows what is nearest to it."""
    every = [b for each in bodies.values() for b in each]
    points, follows = np.concatenate([b[0] for b in every]), np.concatenate([b[4] for b in every])
    led = follows.sum(1) > 0
    for points_of, _, _, _, follows_of in every:
        loose = follows_of.sum(1) <= 0
        if loose.any():
            follows_of[loose] = follows[led][near_to(points_of[loose], points[led], 1)[0][:, 0]]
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
#: The model gives the last of them no left arm: they wear the metal one of the one before.
WORN_OF_ANOTHER = {"plain": ("masked", "Object_16")}
SPINES = ("spine1", "spine2", "spine3")
FINGERS = ("thumb", "index", "middle", "ring", "pinky")


def joints_called(rig, start):
    """The hips of the person whose joints' names start with `start`, and what each joint from there is called."""
    hips = next(b for b in rig.pose.bones if b.name.startswith(start))
    called: dict[str, str] = {}
    for bone in [hips, *hips.children_recursive]:
        plain = re.match(r"([lr] )?[a-z]+", bone.name).group(0)
        if plain == "spine" or plain.split(" ")[-1] in FINGERS:
            # Numbered from the joint nearest the body.
            above = called[bone.parent.name]
            plain += str(int(above[-1]) + 1) if above[:-1] == plain else "1"
        called[bone.name] = plain if plain not in called.values() else bone.name
    return hips, called


def worn_instead(rig, theirs, ours, follows, points, ways):
    """The `points` and `ways` of the corners of what the one whose joints are called `theirs` wears, as the
    joints called alike of `ours` carry it. `follows` is how much the corners follow each name."""
    ours_called, carries = {as_: bone for bone, as_ in ours.items()}, {}
    for bone, as_ in theirs.items():
        carries.setdefault(as_, bone)
    moved, turned = np.zeros_like(points), np.zeros((len(points), 3, 3), "f4")
    for as_, bone in carries.items():
        if as_ not in follows:
            continue
        carried = np.array(rig.matrix_world @ rig.pose.bones[ours_called[as_]].matrix
                           @ rig.pose.bones[bone].matrix.inverted() @ rig.matrix_world.inverted())
        share = follows[as_][:, None]
        moved += share * (points @ carried[:3, :3].T + carried[:3, 3])
        turned += share[..., None] * carried[:3, :3]
    ways = np.einsum("nij,nj->ni", turned, ways)
    return moved, ways / np.maximum(np.linalg.norm(ways, axis=1, keepdims=True), 1e-9)


def streetwear(downloads: Path, which) -> Person:
    """One of the three, standing with their feet on the ground at the middle, 1.8 m tall."""
    meshes = opened(downloads / f"{STREETWEAR}.glb")
    rig = next(o for o in bpy.data.objects if o.type == "ARMATURE")
    names, start = WEARS[which]
    hips, called = joints_called(rig, start)
    whose, of_another = WORN_OF_ANOTHER.get(which, (which, None))
    # A joint named twice, as a shoulder made of two, is taken for the first of them.
    theirs = {
        bone: as_ if as_ in called.values() else re.match(r"([lr] )?[a-z]+", bone).group(0)
        for bone, as_ in joints_called(rig, WEARS[whose][1])[1].items()
    }
    joints = {called[b.name]: np.array(rig.matrix_world @ b.head) for b in [hips, *hips.children_recursive]}
    parents = {called[b.name]: called[b.parent.name] for b in hips.children_recursive}
    size = 0.56
    middle = np.array([joints["hips"][0], joints["hips"][1], 0.0])
    put = lambda p: (p - middle) * size @ np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]])
    joints = {j: put(p) for j, p in joints.items()}
    bodies: dict[str, list] = {}
    for name in [*names, *([of_another] if of_another else [])]:
        o = meshes[name]
        points, ways, st, faces, vertex = triangles(o)
        groups = {g.index: (theirs if name == of_another else called).get(g.name) for g in o.vertex_groups}
        follows = np.zeros((len(o.data.vertices), len(joints)), "f4")
        order = {j: i for i, j in enumerate(joints)}
        for v in o.data.vertices:
            for g in v.groups:
                if groups[g.group] in order:
                    follows[v.index, order[groups[g.group]]] += g.weight
        follows /= np.maximum(follows.sum(1, keepdims=True), 1e-6)
        follows = follows[vertex]
        if name == of_another:
            points, ways = worn_instead(rig, theirs, called, {j: follows[:, i] for j, i in order.items()}, points, ways)
        look = "Streetwear" if o.data.materials[0].name.split(".")[0] == "material" else "StreetwearParts"
        bodies.setdefault(look, []).append((put(points), ways @ np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]]), st, faces, follows))
    it = Person(joined(bodies), joints, parents)
    it.shift(np.array([0, -min(b[0][:, 1].min() for b in it.bodies.values()), 0]))
    return it


def standing(it: Person):
    """Legs straight down under the hips, feet ahead and a little outward."""
    for s in "lr":
        it.aim(f"{s} leg", f"{s} knee", (0, -1, 0))
        it.aim(f"{s} knee", f"{s} foot", (0, -1, 0.02))
        way = it.joints[f"{s} toes"] - it.joints[f"{s} foot"]
        long, out = math.hypot(way[0], way[2]), math.radians(7)
        it.aim(f"{s} foot", f"{s} toes", (long * math.sin(out) * np.sign(it.joints[f"{s} leg"][0]), way[1], -long * math.cos(out)))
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


#: Its wheels, by where along it and how high their axles are and how far their tires reach, in the model's meters.
WHEELS = {"front": (-0.823, 0.314, 0.32), "rear": (0.829, 0.334, 0.352)}


def turning(points, faces, along, high, reach):
    """Which of `faces` turn with the wheel there: the pieces round its axle, no fork, chain or brake."""
    _, same = np.unique(np.round(points, 4), axis=0, return_inverse=True)
    pieces = pieces_of(same.reshape(-1)[faces])
    turns = np.zeros(len(faces), bool)
    for piece in np.unique(pieces):
        mine = pieces == piece
        at = points[faces[mine]].reshape(-1, 3)[:, 1:] - (along, high)
        away = np.hypot(*at.T)
        if away.max() > reach + 0.012:
            continue
        # Round its axle on every side, or one of the spokes and bolts that are.
        ways = np.histogram(np.arctan2(at[:, 1], at[:, 0]), 8, (-np.pi, np.pi), weights=away > 0.004)[0]
        turns |= mine & bool((ways > 0).all())
    return turns


def squared(corners):
    """Where the middle of the wheel of `corners` is, and the turns about Y and then Z, in degrees, and the matrix of
    both, that its axle has from X: a model may be made with its front wheels steered."""
    middle, matrix = np.zeros(3), np.eye(3)
    for _ in range(4):
        at = (corners - middle) @ matrix
        away = np.hypot(at[:, 1], at[:, 2])
        tire = at[away > 0.8 * away.max()]
        round_it = np.floor(np.arctan2(tire[:, 2], tire[:, 1]) / (2 * np.pi) * 36).astype(int) % 36
        each = [tire[round_it == i] for i in np.unique(round_it)]
        outer = np.array([e[np.argmax(np.hypot(e[:, 1], e[:, 2]))] for e in each])
        sides = np.array([(e[:, 0].min() + e[:, 0].max()) / 2 for e in each])
        y, z, _ = np.linalg.lstsq(np.c_[2 * outer[:, 1:], np.ones(len(outer))], (outer[:, 1:] ** 2).sum(1), rcond=None)[0]
        by_y, by_z, x = np.linalg.lstsq(np.c_[outer[:, 1:], np.ones(len(outer))], sides, rcond=None)[0]
        middle = middle + matrix @ np.array([x, y, z])
        axle = matrix @ np.array([1.0, -by_y, -by_z])
        axle /= np.linalg.norm(axle)
        about_y, about_z = -math.asin(axle[2]), math.atan2(axle[1], axle[0])
        matrix = turn(Z, math.degrees(about_z)) @ turn(Y, math.degrees(about_y))
    return middle, (math.degrees(about_y), math.degrees(about_z)), matrix


class Steering:
    """What of the motorbike turns with its front wheel, and about what. It was made with its bars turned: what is as
    it is mirrored in its middle is its body, and the axis both its body's middle and its front wheel's go through is
    the one it is steered about."""

    #: The looks of its fork and bars, and where along it and how high nothing of them is behind or below.
    LOOKS, BEHIND = ("Bike12", "Bike9"), -0.3

    def __init__(self, every):
        """`every` holds each look's corners, but the wheels', and which piece each is of; and the front wheel's corners."""
        *bodies, tire = every
        middle, _, square = squared(tire)
        of_wheel = square[:, 0]
        axis = np.cross(X, of_wheel)
        self.axis = axis / np.linalg.norm(axis)
        # Where the axis is over its middle, as high as the wheel's axle.
        self.at = np.array([0.0, middle[1], middle[2] - middle[0] * of_wheel[0] / of_wheel[2]])
        self.straight = between(of_wheel, X)
        points = np.concatenate([p for _, p, _ in bodies])
        near = KDTree(len(points))
        for i, p in enumerate(points):
            near.insert(p, i)
        near.balance()
        labels = []
        for look, corners, pieces in bodies:
            fork = np.zeros(len(corners), bool)
            for piece in np.unique(pieces) if look in self.LOOKS else ():
                mine = pieces == piece
                its = corners[mine]
                if its[:, 2].max() > self.BEHIND:
                    continue
                some = its[np.linspace(0, len(its) - 1, min(len(its), 150)).astype(int)]
                off = np.median([near.find(p)[2] for p in some * (-1, 1, 1)])
                fork |= mine & bool(off > 0.0055 or np.hypot(*(its.mean(0) - middle)[1:]) < 0.2)
            labels.append(fork)
        fork = np.concatenate(labels)
        self.found = KDTree(len(points))
        for i, p in enumerate(points):
            self.found.insert(p, i)
        self.found.balance()
        # What reaches down to the wheel is the fork, and the rest the bars that turn it.
        self.part = np.zeros(len(points), int)
        start = 0
        for (_, corners, pieces), label in zip(bodies, labels):
            for piece in np.unique(pieces[label]):
                mine = pieces == piece
                self.part[start : start + len(corners)][mine] = 1 if corners[mine, 1].min() < 0.7 else 2
            start += len(corners)

    def parts(self, points, faces):
        """Which part each of `faces` is of: 0 its body, 1 its fork, 2 its bars."""
        _, same = np.unique(np.round(points, 4), axis=0, return_inverse=True)
        pieces = pieces_of(same.reshape(-1)[faces])
        parts = np.zeros(len(faces), int)
        for piece in np.unique(pieces):
            mine = pieces == piece
            corners = points[np.unique(faces[mine])]
            some = corners[np.linspace(0, len(corners) - 1, min(len(corners), 60)).astype(int)]
            parts[mine] = np.bincount([self.part[self.found.find(p)[1]] for p in some]).argmax()
        return parts

    def straightened(self, points):
        return (points - self.at) @ self.straight.T + self.at

    @property
    def upright(self):
        """The turn that stands Y along the axis."""
        return turn(X, self.rake)

    @property
    def rake(self):
        return math.degrees(math.atan2(self.axis[2], self.axis[1]))


#: How far a hand is from the middle of the grip it holds: out, up and back.
FROM_THE_GRIP = (0.012, 0.062, 0.082)


def motorbike(downloads: Path):
    meshes = opened(downloads / f"{MOTORBIKE}.glb")
    upright = turn(Y, -5.3)
    around = np.array([[-1, 0, 0], [0, 0, 1], [0, 1, 0]]).T
    looks, every, tires = {}, [], {wheel: [] for wheel in WHEELS}
    for o in meshes.values():
        looks[o.data.materials[0].name] = "Bike" + re.search(r"(\d+)SG", o.data.materials[0].name).group(1)
        points, _, _, faces, _ = triangles(o)
        points = points @ upright.T
        placed = points @ around * BIKE_SIZE
        spins = np.zeros(len(faces), bool)
        for wheel, there in WHEELS.items():
            turns = turning(points, faces, *there)
            tires[wheel].append(placed[faces[turns]].reshape(-1, 3))
            spins |= turns
        used, back = np.unique(faces[~spins], return_inverse=True)
        if len(used):
            _, same = np.unique(np.round(placed[used], 4), axis=0, return_inverse=True)
            same = same.reshape(-1)
            pieces = np.zeros(len(used), int)
            pieces[back] = np.repeat(pieces_of(same[back.reshape(-1, 3)]), 3).reshape(back.shape)
            every.append((looks[o.data.materials[0].name], placed[used], pieces))
    # A wheel is of a few looks. Its tire, which is round all the way, says where its axle is for all of them.
    front, rear = (max(tires[wheel], key=lambda corners: np.hypot(*(corners - corners.mean(0))[:, 1:].T).max() if len(corners) else 0) for wheel in WHEELS)
    steering = Steering([*every, front])
    forwards = lambda placed: (steering.straightened(placed) - steering.at) @ steering.upright
    axles = {"front": squared(forwards(front)), "rear": squared(rear)}
    for o in meshes.values():
        points, ways, st, faces, _ = triangles(o, 0.36)
        points, ways = points @ upright.T, ways @ upright.T
        # It is ridden, so its stand is not down.
        stand = (points[:, 2] < 0.25) & (np.abs(points[:, 1]) < 0.12) & (points[:, 0] > 0.115)
        faces = faces[~stand[faces].any(1)]
        name = looks[o.data.materials[0].name]
        placed, ways = points @ around * BIKE_SIZE, ways @ around
        ahead, behind = (turning(points, faces, *WHEELS[wheel]) for wheel in ("front", "rear"))
        if behind.any():
            axle, _, square = axles["rear"]
            keep("motorbike_rear", name, (placed - axle) @ square, ways @ square, st, faces[behind])
            KEPT["motorbike@rear"] = np.array([*axle, WHEELS["rear"][2] * BIKE_SIZE])
        # What is steered stands straight, about the axis it is steered by.
        forward = forwards(placed)
        turned = ways @ steering.straight.T @ steering.upright
        if ahead.any():
            axle, _, square = axles["front"]
            keep("motorbike_front", name, (forward - axle) @ square, turned @ square, st, faces[ahead])
            KEPT["motorbike@front"] = np.array([*axle, WHEELS["front"][2] * BIKE_SIZE])
        faces = faces[~(ahead | behind)]
        if not len(faces):
            continue
        parts = steering.parts(placed, faces)
        for part, shape in enumerate(("motorbike", "motorbike_fork", "motorbike_bars")):
            if (parts == part).any():
                keep(shape, name, placed if part == 0 else forward, ways if part == 0 else turned, st, faces[parts == part])
    # Its rear tire stands on the road, and so does its front one, which its fork is put lower for.
    lowest = KEPT["motorbike@rear"][1] - KEPT["motorbike@rear"][3]
    for k, v in KEPT.items():
        if k.startswith("motorbike|") and k.endswith("points") or k == "motorbike@rear":
            v[..., 1] -= lowest
    KEPT["motorbike@steering"] = np.array([steering.at[1] - lowest, steering.at[2], steering.rake])
    *axle, reach = KEPT["motorbike@front"]
    KEPT["motorbike@front"] = np.array([*axle, reach, reach - (KEPT["motorbike@steering"][0] + (steering.upright @ axle)[1])])
    bars = np.concatenate([v for k, v in KEPT.items() if k.startswith("motorbike_bars|") and k.endswith("points")])
    ends = lambda corners: (corners.min(0), corners.max(0))
    KEPT["motorbike@grips"] = np.array([sum(ends(bars[side * bars[:, 0] > 0.17])) / 2 for side in (-1, 1)])
    pictures(downloads / f"{MOTORBIKE}.glb", looks)


def riding(it: Person, t):
    """Puts someone on the motorbike as they sit at `t` seconds: their hands stay on its bars and their feet on
    its pegs while they breathe, shift their weight into its lean and look about them."""
    left, up = eased(t, LOOKS)
    slow = 1 - min(pace(t) / 2.6, 1)
    wave = lambda hertz, off: math.sin(2 * math.pi * round(hertz * SECONDS) / SECONDS * t + off)
    breath, leans = wave(0.3, 0), lean(t)
    # Their own weight goes on as the motorbike brakes or pulls, and sinks and rises on its seat over each bump.
    pushed, jolt = felt(t)
    seat = np.array([0.012 * wave(0.12, 1) - 0.0016 * leans, 0.905 + jolt, 0.235 - 0.012 * slow])
    middle = (it.joints["l leg"] + it.joints["r leg"]) / 2
    it.shift(seat - middle)
    it.spin("hips", turn(X, -26 + 5 * slow + 2.2 * pushed))
    it.shift(seat - (it.joints["l leg"] + it.joints["r leg"]) / 2)
    high, back, rake = KEPT["motorbike@steering"]
    bars = turn(X, rake) @ turn(Y, steered(t)) @ turn(X, -rake)
    wrists = {}
    for s in "lr":
        x = side(it, s)
        grip = turn(X, rake) @ KEPT["motorbike@grips"][int(x > 0)] + np.array([x * FROM_THE_GRIP[0], *FROM_THE_GRIP[1:]])
        wrists[s] = bars @ grip + (0, high, back)
    # They bend forward, and turn from their hips, as far as brings both hands to the bars.
    held = {j: p.copy() for j, p in it.joints.items()}, {j: m.copy() for j, m in it.placed.items()}
    bent, twisted = 0.0, 0.0
    for _ in range(12):
        it.joints, it.placed = ({j: v.copy() for j, v in each.items()} for each in held)
        for spine in SPINES:
            it.spin(spine, turn(X, -bent) @ turn(Y, twisted))
        upon_the_bars(it, leans, left, up, slow, breath, wave, bent)
        short = {}
        for s in "lr":
            shoulder, elbow, wrist = (it.joints[f"{s} {j}"] for j in ("arm", "forearm", "hand"))
            long = np.linalg.norm(elbow - shoulder) + np.linalg.norm(wrist - elbow)
            short[s] = np.linalg.norm(wrists[s] - shoulder) - 0.95 * long
        bent += 45 * max(short["l"], short["r"])
        twisted += 40 * (short["r"] - short["l"])
    for s in "lr":
        x = side(it, s)
        it.reach(f"{s} leg", f"{s} knee", f"{s} foot", (x * 0.205, 0.49, 0.36), (x * (0.45 + 0.05 * wave(0.2, x)), 0.35, -1))
        it.aim(f"{s} foot", f"{s} toes", (x * 0.12, -0.42, -1))
        it.reach(f"{s} arm", f"{s} forearm", f"{s} hand", wrists[s], (x * 1.0, -0.35 - 0.1 * breath, 0.35))
        it.aim(f"{s} hand", f"{s} middle1", bars @ (0, -0.22, -1))
    return it


def upon_the_bars(it: Person, leans, left, up, slow, breath, wave, bent):
    """Their back, neck and head as they sit, looking ahead however far `bent` they are."""
    # They sit up as they slow down, and stay more upright than the motorbike leans.
    for spine, by in zip(SPINES, (-7, -9, -9)):
        it.spin(spine, turn(X, by + 3.4 * slow + 0.8 * breath + 0.5 * wave(1.7, 2)) @ turn(Z, -0.2 * leans + 1.1 * wave(0.16, 2)) @ turn(Y, 0.07 * left))
    it.spin("neck", turn(Y, 0.33 * left) @ turn(X, 16 + bent - 4 * slow + 0.3 * up - 0.8 * breath))
    it.spin("head", turn(Y, 0.5 * left) @ turn(X, 20 + 1.6 * bent - 4 * slow + 0.6 * up + 0.7 * wave(0.9, 0)) @ turn(Z, -0.12 * leans))


def rider(downloads: Path, which="hooded"):
    it = standing(streetwear(downloads, which))
    held = {j: p.copy() for j, p in it.joints.items()}, {j: m.copy() for j, m in it.placed.items()}

    def seated(t):
        it.joints, it.placed = ({j: v.copy() for j, v in each.items()} for each in held)
        return riding(it, t)

    # Their fingers round the bars, from the first pose, are bent once: they go with their hands.
    first = seated(0.0)
    for s in "lr":
        curled(first, s, -48, X)
    joints, _ = first.rigged("rider")
    rest = {j: first.placed[j][:3, :3].copy() for j in joints}
    times = np.arange(0, SECONDS + 1e-6, 0.1)
    turns, places = np.zeros((len(times), len(joints), 3, 3)), np.zeros((len(times), len(joints), 3))
    for i, t in enumerate(times):
        now = seated(t)
        for k, j in enumerate(joints):
            turns[i, k], places[i, k] = now.placed[j][:3, :3] @ rest[j].T, now.joints[j]
    KEPT["rider@ride@turns"], KEPT["rider@ride@places"] = turns.astype("f4"), places.astype("f4")


#: Each car: its file, the way its front looks in it, how long it is, and what its materials are called here.
CARS = {
    "sportscar": ("b4301ff99d214d16a7a43708a5866bf0", 180, 4.6, {"Vehicle": "SportsCar"}),
    "sedan": ("da77a8c75ddd4d7a8391912ba35735b8", 0, 4.4, {"large_car_body_mat": "Sedan", "large_car_glass_mat": "CarGlass", "large_car_wheels_mat": "SedanWheels"}),
    "taxi": ("9e8f92a215784f3d8aaaaeab1bef54c4", 90, 4.9, {"Taxi_old_body": "Taxi", "UCB_BOTTOM": "TaxiBottom", "UCB_GLASS_CLEAN": "CarGlass", "RIMSTOCK_05": "TaxiWheels", "GEN4DR_INTERIOR": "TaxiInside", "Numberplates": "TaxiPlates"}),
    "flyer": ("738a78a4c9154614b90029bf8bb80d61", -90, 7.0, {"Molnia": "Flyer"}),
}


#: The cars whose wheels are of the same look as the rest of them: how far out, how high and how far along each axle is
#: on either end, and how far a wheel reaches round it.
ROUND = {"sportscar": (0.60, 0.346, (-1.234, 1.221), 0.37)}


def of_a_wheel(points, faces):
    """Which of `faces` are of a wheel of the sports car: the pieces that lie within one."""
    out, high, ends, reach = ROUND["sportscar"]
    _, same = np.unique(np.round(points, 4), axis=0, return_inverse=True)
    pieces = pieces_of(same.reshape(-1)[faces])
    corners = points[faces]
    within = (np.abs(corners[..., 0]) > out) & np.any([np.hypot(corners[..., 1] - high, corners[..., 2] - end) < reach for end in ends], 0)
    outside = np.unique(pieces[~within.all(1)])
    return ~np.isin(pieces, outside)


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
        held = [(look, (points - middle) * long / (high - low)[2], *rest) for look, points, *rest in held]
        turns = [np.ones(len(faces), bool) if look.endswith("Wheels") else of_a_wheel(points, faces) if name in ROUND else np.zeros(len(faces), bool) for look, points, _, _, faces in held]
        wheeled = [points[faces[t]] for (_, points, _, _, faces), t in zip(held, turns) if t.any()]
        for i, (x, z) in enumerate(((-1, -1), (1, -1), (-1, 1), (1, 1)) if wheeled else ()):
            of_this = lambda corners: (corners.mean(1)[:, 0] * x > 0) & (corners.mean(1)[:, 2] * z > 0)
            corners = np.concatenate([each[of_this(each)].reshape(-1, 3) for each in wheeled])
            axle, _, square = squared(corners)
            KEPT[f"{name}@wheel{i}"] = np.array([*axle, ((corners - axle) @ square)[:, 1].max()])
            for (look, points, ways, st, faces), t in zip(held, turns):
                mine = faces[t & of_this(points[faces])]
                if len(mine):
                    keep(f"{name}_wheel{i}", look, (points - axle) @ square, ways @ square, st, mine)
        for (look, points, ways, st, faces), t in zip(held, turns):
            if not t.all():
                keep(name, look, points, ways, st, faces[~t])
        pictures(downloads / f"{file}.glb", {k: v for k, v in looks.items() if v != "CarGlass"})


RUNNER = "bd161bb708a941f0b436c2e95eafc755"


def runner(downloads: Path, like: Person):
    """Someone without joints of their own, who gets those of `like`, standing the same: each corner follows
    what the nearest of theirs does. They wear the hat of the other model."""
    hat = opened(downloads / f"{STREETWEAR}.glb")["Object_10"]
    h_points, h_ways, h_st, h_faces, _ = triangles(hat)
    h_points = h_points * 0.56 @ np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]])
    low, high = h_points.min(0), h_points.max(0)
    meshes = opened(downloads / f"{RUNNER}.glb")
    around = np.array([[-1, 0, 0], [0, 0, 1], [0, 1, 0]]).T
    looks = {"Head1": "RunnerHead", "Mask1": "RunnerMask", "Chest2": "RunnerJacket", "Legs2": "RunnerLegs", "material": "RunnerEyes"}
    theirs = [(at, follows) for _, at, _, _, _, follows in like.posed()]
    near, follows_near = np.concatenate([at for at, _ in theirs]), np.concatenate([f for _, f in theirs])
    tall = max(triangles(o)[0][:, 2].max() for o in meshes.values()) / near[:, 1].max()
    joints, held = {j: p * tall for j, p in like.joints.items()}, {}
    for o in meshes.values():
        name = o.data.materials[0].name.split(".")[0]
        if name not in looks:
            continue
        points, ways, st, faces, _ = triangles(o)
        points, ways = points @ around, ways @ around
        which, away = near_to(points, near * tall, 6)
        if looks[name] == "RunnerLegs":
            # A hand hangs nearer to the wide shorts than the thigh in them does, which moves them.
            of_an_arm = [i for i, joint in enumerate(joints) if any(part in joint for part in ("arm", "hand", *FINGERS))]
            others = np.flatnonzero(follows_near[:, of_an_arm].sum(1) < 0.01)
            of_the_legs = points[:, 1] < 1.4 * tall
            to_others, away[of_the_legs] = near_to(points[of_the_legs], near[others] * tall, 6)
            which[of_the_legs] = others[to_others]
        share = 1 / (away + 0.004)
        follows = np.einsum("nk,nkj->nj", share / share.sum(1, keepdims=True), follows_near[which]).astype("f4")
        held.setdefault(looks[name], []).append((points, ways, st, faces, follows))
    crown = np.concatenate([b[0] for b in held["RunnerHead"]])
    crown = crown[crown[:, 1] > crown[:, 1].max() - 0.12]
    size = 1.2 * (crown.max(0) - crown.min(0))[2] / (high - low)[2]
    at = (h_points - (low + high) / 2) * size + (crown.max(0) + crown.min(0)) / 2
    at[:, 1] += crown[:, 1].max() + 0.02 - at[:, 1].max()
    at[:, 2] -= 0.006
    follows = np.zeros((len(at), len(joints)), "f4")
    follows[:, list(joints).index("head")] = 1
    held["StreetwearParts"] = [(at, h_ways @ np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]]), h_st, h_faces, follows)]
    pictures(downloads / f"{RUNNER}.glb", looks)
    it = Person(joined(held), joints, like.parents)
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
                if groups[g.group] in order:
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


def shown_on_its_display():
    """Lights the motorbike's display as its map is colored, the map dark as at night: the model lights all of it
    the same."""
    of = lambda kind: HERE / "textures" / f"Bike12_{kind}.jpg"
    color, glow = (np.asarray(Image.open(of(kind)).convert("RGB")).astype("f4") for kind in ("color", "glow"))
    down, across = slice(30, 160), slice(912, 978)
    lit = (glow[down, across].max(-1, keepdims=True) > 40).astype("f4")
    seen = color[down, across] / 255
    vivid = seen.max(-1, keepdims=True) - seen.min(-1, keepdims=True)
    shown = np.where(vivid > 0.25, seen * 0.45, (1 - seen.mean(-1, keepdims=True)) * np.array([0.10, 0.34, 0.42]) + np.array([0.004, 0.012, 0.022]))
    for kind, picture, instead in (("glow", glow, shown * 255), ("color", color, 8.0)):
        picture[down, across] = picture[down, across] * (1 - lit) + instead * lit
        Image.fromarray(np.uint8(np.clip(picture, 0, 255))).save(of(kind), quality=92)


def main():
    downloads = Path(sys.argv[-1]) / "m"
    (HERE / "textures").mkdir(exist_ok=True)
    motorbike(downloads)
    shown_on_its_display()
    rider(downloads)
    recordings = [Walk(Recording(path)) for path in sorted((downloads.parent / "walks").glob("*.bvh"))]
    names = [path.stem.removesuffix("_FW") for path in sorted((downloads.parent / "walks").glob("*.bvh"))]

    def on_their_joints(name, it, holding=None):
        """Writes someone and how their joints go through each walk, holding an umbrella on the side `holding` and,
        for whoever has none, without."""
        joints, parents = it.rigged(name)
        for walk, called in zip(recordings, names):
            for held in {None, holding}:
                turns, places, size = walked(walk, joints, parents, held)
                # Their soles rest on the ground: the joints' own way leaves them a little off it.
                every = np.concatenate([at for _, at, *_ in it.posed()])
                follows = np.concatenate([b[5] for b in it.posed()])
                soles = every[:, 1] < 0.03
                feet = [f"{s} {j}" for s in "lr" for j in ("foot", "toes")]
                shares = np.stack([it.follow(follows[soles], j) for j in feet], 1)
                shares /= np.maximum(shares.sum(1, keepdims=True), 1e-6)
                high = sum(shares[:, i] * (np.einsum("fi,ni->fn", turns[j][:, 1], every[soles] - joints[j]) + places[j][:, 1:2]) for i, j in enumerate(feet))
                off = np.median(high.min(1))
                places = {j: at - [0, off, 0] for j, at in places.items()}
                key = f"{name}@{called}" + ("@held" if held else "")
                KEPT[f"{key}@turns"] = np.stack([turns[j] for j in joints], 1).astype("f4")
                KEPT[f"{key}@places"] = np.stack([places[j] for j in joints], 1).astype("f4")
                KEPT[f"{key}@speed"] = np.array(walk.speed * size)

    legs = []
    for which in WEARS:
        it = standing(streetwear(downloads, which))
        legs.append(legs_of(it, "Streetwear"))
        s = {"hooded": "l", "plain": "r"}.get(which)
        for each in "lr":
            if each != s:
                hanging_arm(it, each)
        if s:
            umbrella_arm(it, s, (side(it, s) * 0.23, 1.24, -0.27))
            KEPT[f"{which}@hand"] = np.asarray((side(it, s) * 0.22, 1.27, -0.32), "f4")
        on_their_joints(which, it, s)
    it = standing(suited(downloads))
    for s in "lr":
        hanging_arm(it, s)
    on_their_joints("runner", runner(downloads, it))
    it = standing(suited(downloads))
    umbrella_arm(it, "r", (side(it, "r") * 0.23, 1.20, -0.27))
    KEPT["suited@hand"] = np.asarray((side(it, "r") * 0.22, 1.23, -0.32), "f4")
    hanging_arm(it, "l")
    on_their_joints("suited", it, "r")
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
