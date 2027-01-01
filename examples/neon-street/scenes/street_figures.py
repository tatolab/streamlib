# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Who and what moves along the neon street: people, some under umbrellas, a motorbike and its rider,
cars, flying cars and paper in the wind. Their bodies are downloaded models, made ready by `street_models_in_blender.py`,
and each faces -Z. People and the rider bend on their own joints, by recordings of people who walked; the rest are shapes
placed many times."""

from __future__ import annotations

import math

import numpy as np
import street_ride as ride
import street_weight as weight
from pxr import Gf, Usd, UsdGeom, UsdSkel, Vt
from street_feet import Soles, planted
from street_parts import CURB_HEIGHT, HERE, Pieces, Street, mesh

#: The frames, at 60 a second, the street moves through before it starts again.
LAST = 1500
#: How many of those frames one kept pose of someone who walks stands for.
EVERY = 2
#: The arrays `street_models_in_blender.py` writes, by their names.
MODELS: dict[str, np.ndarray] = {}
UMBRELLAS = {
    "UmbrellaBlack": ((0.01, 0.01, 0.012), 0.22),
    "UmbrellaTeal": ((0.008, 0.075, 0.08), 0.24),
    "UmbrellaRed": ((0.17, 0.01, 0.018), 0.24),
    "UmbrellaClear": ((0.32, 0.36, 0.4), 0.12),
}
#: Who walks by: the model each is, and what its upper body wears in place of the model's own.
PEOPLE = {
    "hooded": ("hooded", {}), "hooded_red": ("hooded", {"Streetwear": "StreetwearRed"}), "hooded_teal": ("hooded", {"Streetwear": "StreetwearTeal"}),
    "masked": ("masked", {}), "masked_sand": ("masked", {"Streetwear": "StreetwearSand"}),
    "plain": ("plain", {}), "plain_sand": ("plain", {"Streetwear": "StreetwearSand"}), "plain_red": ("plain", {"Streetwear": "StreetwearRed"}),
    "suited": ("suited", {}), "suited_pink": ("suited", {"Suit": "SuitPink"}),
    "runner": ("runner", {}), "runner_yellow": ("runner", {"RunnerJacket": "RunnerJacketYellow"}),
}  # fmt: skip
#: How bright the white of each look's glow picture is.
GLOWS = {"Suit": 5.0, "Bike11": 9.0, "Bike12": 9.0, "Bike6": 14.0, "Bike7": 2.5, "RunnerMask": 5.0, "RunnerJacket": 2.0, "RunnerLegs": 3.5, "SportsCar": 4.0, "Flyer": 16.0}


class Body:
    """Triangles that share one look, and for someone who bends the joints each corner follows and how much."""

    def __init__(self, points, faces, st, ways, follows=None):
        self.held, self.follows = (points, faces, st, ways), follows

    def write(self, stage, path, look):
        it = mesh(stage, path, *self.held[:3], look, self.held[3])
        if self.follows is not None:
            bound, (joints, shares) = UsdSkel.BindingAPI.Apply(it.GetPrim()), self.follows
            bound.CreateJointIndicesPrimvar(False, 4).Set(Vt.IntArray.FromNumpy(joints.reshape(-1).astype("i4")))
            bound.CreateJointWeightsPrimvar(False, 4).Set(Vt.FloatArray.FromNumpy(shares.reshape(-1).astype("f4")))
            bound.CreateSkeletonRel().SetTargets(["/Prop/Skeleton"])


def bodies(name):
    """The bodies of the shape `name`, by look."""
    held: dict[str, list] = {}
    for key in MODELS:
        shape, _, rest = key.partition("|")
        if shape == name and rest.endswith("|points"):
            at = key.removesuffix("points")
            kinds = ("points", "faces", "st", "ways", *(("joints", "shares") if f"{at}joints" in MODELS else ()))
            held.setdefault(rest.split("|")[0], []).append([MODELS[at + kind] for kind in kinds])
    joined = {}
    for look, each in held.items():
        starts = np.cumsum([0] + [len(b[0]) for b in each])
        points = np.concatenate([b[0] for b in each])
        # A model's part this shape shows nothing of is folded to a point.
        if np.ptp(points, axis=0).max() == 0:
            continue
        rest = [np.concatenate([b[i] for b in each]) for i in range(2, len(each[0]))]
        joined[look] = Body(points, np.concatenate([b[1] + s for b, s in zip(each, starts)]), *rest[:2], rest[2:] or None)
    return joined


def pictured(street: Street, name, wearing=None):
    """The look `name` out of the pictures of its model, with the color of `wearing`."""
    wearing = wearing or name
    if wearing in street.looks:
        return
    of = lambda who, kind: f"./textures/{who}_{kind}.jpg" if (HERE / "textures" / f"{who}_{kind}.jpg").exists() else None
    both = of(name, "orm")
    street.look(wearing, of(wearing, "color"), roughness=(both, "g") if both else 0.35, metallic=(both, "b") if both else 0.0, normal=of(name, "normal"),
                emissive=of(wearing, "glow") or of(name, "glow"), glow=GLOWS.get(name, 1.0))


def _matrices(places):
    return Vt.Matrix4dArray([Gf.Matrix4d().SetTranslate(Gf.Vec3d(*map(float, at))) for at in places])


def _joints_of(model):
    """Someone's joints as USD names them, each by the way to it, where they are, and which each hangs from."""
    parents, paths = MODELS[f"{model}@parents"], []
    for joint, up in zip(MODELS[f"{model}@joints"], parents):
        name = str(joint).replace(" ", "_")
        paths.append(f"{paths[up]}/{name}" if up >= 0 else name)
    return paths, MODELS[f"{model}@places"], parents


def skeleton_of(model):
    """Writes the joints of `model` beside its bodies, in the file of the shape."""

    def write(stage):
        it, (paths, places, parents) = UsdSkel.Skeleton.Define(stage, "/Prop/Skeleton"), _joints_of(model)
        it.CreateJointsAttr(paths)
        it.CreateBindTransformsAttr(_matrices(places))
        it.CreateRestTransformsAttr(_matrices([at - (places[up] if up >= 0 else 0) for at, up in zip(places, parents)]))

    return write


def _quaternions(turns):
    """Rotation matrices as quaternions, their real part first."""
    m, held = turns, np.empty((*turns.shape[:-2], 4))
    trace = m[..., 0, 0] + m[..., 1, 1] + m[..., 2, 2]
    sizes = np.stack([trace, *(2 * m[..., i, i] - trace for i in range(3))], -1)
    most = sizes.argmax(-1)
    for case in range(4):
        i, j, k = (case - 1) % 3, case % 3, (case + 1) % 3
        if case == 0:
            row = [1 + trace, m[..., 2, 1] - m[..., 1, 2], m[..., 0, 2] - m[..., 2, 0], m[..., 1, 0] - m[..., 0, 1]]
        else:
            row = [m[..., k, j] - m[..., j, k], None, None, None]
            row[1 + i], row[1 + j], row[1 + k] = 1 + 2 * m[..., i, i] - trace, m[..., j, i] + m[..., i, j], m[..., k, i] + m[..., i, k]
        held[most == case] = np.stack(row, -1)[most == case]
    return held / np.linalg.norm(held, axis=-1, keepdims=True)


def bending(street: Street, path, shape, model, turns, places, codes):
    """Puts the shape `shape` of `model` at `path`, its joints turned by `turns` from how they stand and at
    `places`, a row at each of the time `codes`. What they do is a file of its own beside the shapes."""
    paths, _, parents = _joints_of(model)
    folder, name = HERE / "props" / "motions", path.replace("/", "_")
    folder.mkdir(parents=True, exist_ok=True)
    stage = Usd.Stage.CreateNew(str(folder / f"{name}.usdc"))
    it = UsdSkel.Animation.Define(stage, "/Motion")
    stage.SetDefaultPrim(it.GetPrim())
    stage.SetTimeCodesPerSecond(60)
    it.CreateJointsAttr(paths)
    it.CreateScalesAttr(Vt.Vec3hArray(len(paths), Gf.Vec3h(1, 1, 1)))
    ups = [None if up < 0 else up for up in parents]
    own = np.stack([turns[:, i] if up is None else np.einsum("nji,njk->nik", turns[:, up], turns[:, i]) for i, up in enumerate(ups)], 1)
    at = np.stack([places[:, i] if up is None else np.einsum("nji,nj->ni", turns[:, up], places[:, i] - places[:, up]) for i, up in enumerate(ups)], 1)
    spun, moved = it.CreateRotationsAttr(), it.CreateTranslationsAttr()
    for code, q, p in zip(codes, _quaternions(own).astype("f4"), at.astype("f4")):
        spun.Set(Vt.QuatfArray([Gf.Quatf(float(a), float(b), float(c), float(d)) for a, b, c, d in q]), float(code))
        moved.Set(Vt.Vec3fArray.FromNumpy(p), float(code))
    stage.GetRootLayer().Save()
    figure = f"/Street/Moving/{path}"
    UsdSkel.Root.Define(street.stage, figure).GetPrim().GetReferences().AddReference(f"./props/made/{shape}.usdc")
    motion = street.stage.DefinePrim(f"{figure}/Motion", "SkelAnimation")
    motion.GetReferences().AddReference(f"./props/motions/{name}.usdc")
    skeleton = street.stage.OverridePrim(f"{figure}/Skeleton")
    UsdSkel.BindingAPI.Apply(skeleton).CreateAnimationSourceRel().SetTargets([motion.GetPath()])


def modeled(street: Street, shape, name, wearing=None, more=None):
    parts = {}
    for look, body in bodies(name).items():
        if look not in street.looks:
            pictured(street, look)
        worn = (wearing or {}).get(look, look)
        pictured(street, look, worn)
        parts[worn] = body
    street.shape(shape, {**parts, **(more or {})}, skeleton_of(name) if f"{name}@joints" in MODELS else None)


def people_shapes(street: Street):
    MODELS.update(np.load(street.downloads / "models.npz"))
    for name, (color, rough) in UMBRELLAS.items():
        street.look(name, color, roughness=rough)
    for shape, (name, wearing) in PEOPLE.items():
        modeled(street, shape, name, wearing)
    for umbrella in UMBRELLAS:
        canopy, metal, center = Pieces(), Pieces(), (0.12, -0.24)
        # Cloth held taut between eight ribs, each panel's middle a little lower and nearer than they are.
        rows = [(0.60 * math.sin(t) / math.sin(1.15), 2.20 - 0.32 * (1 - math.cos(t)) / (1 - math.cos(1.15))) for t in np.linspace(0, 1.15, 9)]
        across = 6
        for i in range(8):
            a, start = 2 * math.pi * i / 8, len(canopy.points)
            for r, y in rows:
                for j in range(across + 1):
                    slack = 4 * (j / across) * (1 - j / across)
                    t, held = a + math.pi / 4 * j / across, r * (1 - 0.075 * slack)
                    canopy.points.append(np.array((center[0] + held * math.cos(t), y - 0.02 * slack * r, center[1] + held * math.sin(t)), "f8"))
                    canopy.st.append((held * math.cos(t), held * math.sin(t)))
            for row in range(len(rows) - 1):
                for j in range(across):
                    first = start + row * (across + 1) + j
                    canopy.smooth.append(len(canopy.faces))
                    canopy.faces.append([first, first + 1, first + across + 2, first + across + 1])
            metal.tube([(center[0] + r * math.cos(a), y - 0.006, center[1] + r * math.sin(a)) for r, y in rows], 0.0035, 5)
        metal.tube([(center[0], 1.05, center[1] - 0.06), (center[0], 1.6, center[1] - 0.03), (center[0], 2.27, center[1])], 0.011, 7)
        metal.tube([(center[0], 1.09, center[1] - 0.058), (center[0], 1.33, center[1] - 0.046)], 0.017, 7)
        street.shape(umbrella.lower(), {umbrella: canopy, "Metal": metal})


def along(points):
    """The way through `points`, x and z, its corners walked round: places 5 cm apart and how far along each is."""
    points = np.asarray(points, "f8")
    far = np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(points, axis=0), axis=1))])
    every = np.arange(0, far[-1], 0.05)
    way = np.stack([np.interp(every, far, points[:, i]) for i in (0, 1)], 1)
    for _ in range(3):
        padded = np.concatenate([way[:1].repeat(9, 0), way, way[-1:].repeat(9, 0)])
        way = np.stack([np.convolve(padded[:, i], np.full(19, 1 / 19), "valid") for i in (0, 1)], 1)
    return way, np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(way, axis=0), axis=1))])


def _tipped(point, x, y, z):
    """`point` turned by an `xformOp:rotateXYZ` of these degrees."""
    return np.array(Gf.Matrix4d(1).SetRotate(Gf.Rotation((1, 0, 0), x) * Gf.Rotation((0, 1, 0), y) * Gf.Rotation((0, 0, 1), z)).Transform(Gf.Vec3d(*map(float, point))))


def person(street: Street, name, who, umbrella, walk, points, height=1.0, first=0.0, haste=1.12):
    """Someone who goes through `points`, x and z, as the recording `walk` walks, `haste` times as fast, from
    `first` of the way through it. Gives the second each foot lands at, and whether it is the right one."""
    model = PEOPLE[who][0]
    key = f"{model}@{walk}" + ("@held" if umbrella else "")
    turns, places = MODELS[f"{key}@turns"], MODELS[f"{key}@places"].astype("f8")
    speed = float(MODELS[f"{key}@speed"]) * haste * height
    way, far = along(points)
    if far[-1] < speed * LAST / 60:
        raise ValueError(f"{name} walks {speed * LAST / 60:.1f} m, and the way is {far[-1]:.1f} m")
    ways = np.gradient(way, axis=0)
    headings = np.degrees(np.unwrap(np.arctan2(-ways[:, 0], -ways[:, 1])))

    def at(code):
        gone = speed * code / 60
        x, z = (float(np.interp(gone, far, way[:, i])) for i in (0, 1))
        return (x, 0.01 + (CURB_HEIGHT - 0.01) * min(max((abs(x) - 5.85) / 0.3, 0), 1), z)

    def turned(code):
        return (0, float(np.interp(speed * code / 60, far, headings)), 0)

    codes = range(0, LAST + 1, 10)
    ways, headed = {c: at(c) for c in codes}, {c: turned(c) for c in codes}
    street.moving(name, at=at(0), turn=turned(0), places=ways, turns=headed)
    if height != 1.0:
        street.sized(name, height)
    kept, codes = np.arange(0, LAST + 1, 10), np.arange(0, LAST + 1, EVERY)
    poses = (first * len(turns) + codes / 2 * haste) % len(turns)
    before, share = np.floor(poses).astype(int), (poses % 1)[:, None, None]
    after = (before + 1) % len(turns)
    mixed = turns[before] * (1 - share[..., None]) + turns[after] * share[..., None]
    now = places[before] * (1 - share) + places[after] * share
    names = [str(j) for j in MODELS[f"{model}@joints"]]
    # Where the engine has them between two of the places kept.
    root = np.stack([np.interp(codes, kept, [ways[c][i] for c in kept]) for i in range(3)], 1)
    yaw = np.radians(np.interp(codes, kept, [headed[c][1] for c in kept]))
    mixed, now, landed = planted(Soles(bodies(model), names, MODELS[f"{model}@places"]), names, mixed, now, root, yaw, height, speed, EVERY / 60)
    bending(street, f"{name}/Figure", who, model, mixed, now, codes)
    if umbrella:
        hand = MODELS[f"{model}@hand"]
        joints = [str(j) for j in MODELS[f"{model}@joints"]]
        mine = next(i for i, j in enumerate(joints) if j.endswith(" hand") and MODELS[f"{model}@places"][i][0] * hand[0] > 0)
        off = now[:, mine] - MODELS[f"{model}@places"][mine]
        tips = {int(c): (40 * o[2], 0, -70 * (o[0] - off[:, 0].mean())) for c, o in zip(codes, off)}
        # It tips about the hand, which stays closed around its handle.
        gripped = np.array([0.12, hand[1], -0.3])
        about = {c: gripped - _tipped(gripped, *tip) for c, tip in tips.items()}
        places = {int(c): tuple(about[int(c)] + o + [hand[0] - 0.12, 0, 0]) for c, o in zip(codes, off)}
        street.moving(f"{name}/Umbrella", umbrella, at=places[0], turn=tips[0], places=places, turns=tips)
    return who, umbrella, [(codes[i] / 60, right) for i, right in landed]


#: Each car's lamps: which end, their look, and each lamp's middle, x and y, and half its width and height.
LAMPS = {
    "sportscar": [(-1, "HeadLamp", 0.58, 0.505, 0.13, 0.018)],
    "sedan": [(-1, "HeadLamp", 0.635, 0.63, 0.048, 0.045), (-1, "HeadLamp", 0.51, 0.63, 0.048, 0.045), (1, "TailLamp", 0.42, 0.665, 0.12, 0.05)],
    "taxi": [(-1, "HeadLamp", 0.76, 0.925, 0.055, 0.055), (-1, "HeadLamp", 0.62, 0.925, 0.055, 0.055), (1, "TailLamp", 0.765, 0.89, 0.03, 0.03), (1, "TailLamp", 0.765, 0.69, 0.03, 0.03)],
    "flyer": [(-1, "HeadLamp", 0.42, 0.42, 0.05, 0.05), (1, "TailLamp", 0.12, 0.5, 0.09, 0.02)],
}  # fmt: skip


#: The brake lamps on each side of what brakes, their middles, x and y, and half their width and height: over what
#: is lit at its tail all night, and wider and far brighter.
BRAKE_LAMPS = {
    "sportscar": [(0.55, 0.754, 0.14, 0.017), (0.55, 0.706, 0.14, 0.017)],
    "sedan": [(0.42, 0.665, 0.135, 0.058)],
    "taxi": [(0.765, 0.89, 0.04, 0.04), (0.765, 0.69, 0.04, 0.04)],
}
#: How long a brake lamp takes to come on, or go out, in time codes.
COMES_ON = 3
#: The point inside the motorbike's tail its brake light shrinks to while it is out.
BIKE_BRAKES = (0.0, 0.945, 0.58)


def lamp(lit: Pieces, points, end, x, y, wide, high, ahead=0.004, about=(0.0, 0.0, 0.0)):
    """Add a lamp to `lit`, `ahead` of the bodywork `points` at that `end`, measured from `about`."""
    near = (np.abs(points[:, 0] - x) < wide + 0.04) & (np.abs(points[:, 1] - y) < high + 0.04) & (points[:, 2] * end > 1.0)
    out = end * float(np.max(points[near, 2] * end)) + end * ahead
    sides = 4 if wide > high * 1.3 else 20
    around = [2 * math.pi * (i + 0.5) / sides for i in range(sides)]
    grown = math.sqrt(2) if sides == 4 else 1.0
    x, y, out = x - about[0], y - about[1], out - about[2]
    rim = [(x + grown * wide * math.cos(t), y + grown * high * math.sin(t), out) for t in around]
    back = [(p[0], p[1], out - end * 0.05) for p in rim]
    middle = (x, y, out)
    for i in range(sides):
        j = (i + 1) % sides
        lit.face(middle, rim[i], rim[j], middle)
        lit.face(rim[i], rim[j], back[j], back[i])


def bodywork(name):
    return np.concatenate([body.held[0] for body in bodies(name).values()])


def lamps(name):
    """The lit lamps of the car `name`, just ahead of its bodywork."""
    points, lit = bodywork(name), {}
    for end, look, x, y, wide, high in LAMPS[name]:
        for side in (-1, 1):
            lamp(lit.setdefault(look, Pieces()), points, end, side * x, y, wide, high)
    return lit


def behind_its_brake_lamps(name, side):
    """The point inside the bodywork of `name` its brake lamps on this `side` shrink to while they are out."""
    points, each = bodywork(name), np.array(BRAKE_LAMPS[name])
    return (side * float(each[0, 0]), float(each[:, 1].mean()), float(points[:, 2].max()) - 0.2)


def braking(pace):
    """Whether the brakes are on at each of `street_weight.TIMES`, for what goes at `pace`: while it slows down, and
    while it is held where it stands."""
    on = (np.gradient(pace, weight.STEP) < -0.35) | (pace <= 0.02)
    # A foot does not leave the pedal and come back within half a second.
    held = np.ones(2 * round(0.25 / weight.STEP) + 1)
    return np.convolve(np.pad(np.convolve(on, held, "same") > 0, len(held) // 2, "edge"), held, "valid") > len(held) - 0.5


def switched(pace, out, lit):
    """What is `out` or `lit` as `braking` says, by time code."""
    on = np.interp(np.arange(0, LAST + 1) / 60, weight.TIMES, braking(pace)) > 0.5
    held = {0: lit if on[0] else out}
    for c in np.flatnonzero(on[1:] != on[:-1]):
        held[int(c)], held[int(c) + COMES_ON] = (out, lit) if on[c + 1] else (lit, out)
    return held


def brake_lamps(street: Street, path, shape, called, pace, at):
    """The brake lamps `shape` at `at` on the body at `path`, shown while it brakes."""
    sizes = switched(pace, 0.01, 1.0)
    street.moving(f"{path}/Brakes{called}", shape, at=at)
    street.sized(f"{path}/Brakes{called}", sizes[0], sizes)


def lifts():
    """What holds the flying car up, and shows its shape at night: a loop of blue light under each side of its
    body, a ring at the end of its tail, and a thin line along each of its sides."""
    lit = Pieces()
    around = [2 * math.pi * i / 24 for i in range(25)]
    for x in (-1, 1):
        for wide, down in ((0.26, 0.03), (0.15, 0.10)):
            lit.tube([(x * 0.71 + wide * math.cos(t), -down, -1.75 + 2.4 * wide * math.sin(t)) for t in around], 0.02, 6)
        lit.tube([(x * wide, 0.42, z) for wide, z in ((1.02, -2.75), (1.2, -2.35), (1.26, -1.8), (1.2, -1.3), (0.72, -0.8), (0.59, -0.3), (0.53, 0.6), (0.4, 1.7), (0.31, 3.3))], 0.011, 5)
    lit.tube([(0.17 * math.cos(t), 0.36 + 0.17 * math.sin(t), 3.53) for t in around], 0.028, 6)
    return {"LiftGlow": lit}


def vehicle_shapes(street: Street):
    street.look("LiftGlow", (0.02, 0.05, 0.06), emissive=(3.0, 13.0, 22.0))
    street.look("TailLamp", (0.05, 0.0, 0.0), emissive=(3.0, 0.06, 0.03))
    street.look("BrakeLamp", (0.05, 0.0, 0.0), emissive=(11.0, 0.1, 0.05))
    street.look("HeadLamp", (0.5, 0.5, 0.5), emissive=(20.0, 22.0, 26.0))
    street.look("CarGlass", (0.008, 0.01, 0.012), roughness=0.04, ior=1.52)
    # Its tail light, lit along the edge of its seat.
    tail = Pieces()
    tail.tube([(0.075, 0.955, 0.60), (0.045, 0.94, 0.668), (-0.045, 0.94, 0.668), (-0.075, 0.955, 0.60)], 0.008, 8)
    modeled(street, "motorbike", "motorbike", more={"TailLamp": tail})
    for wheel in ("motorbike_front", "motorbike_rear", "motorbike_fork", "motorbike_bars", *(f"{car}_wheel{i}" for car in ("sedan", "taxi", "sportscar") for i in range(4))):
        modeled(street, wheel, wheel)
    modeled(street, "rider", "rider", {"Streetwear": "StreetwearRider"})
    # And its brake light, over the same lens and the light under it.
    tail = Pieces()
    tail.tube([(x, y - BIKE_BRAKES[1], z - BIKE_BRAKES[2]) for x, y, z in ((0.078, 0.958, 0.606), (0.047, 0.943, 0.676), (-0.047, 0.943, 0.676), (-0.078, 0.958, 0.606))], 0.013, 8)
    tail.tube([(x, 0.965 - BIKE_BRAKES[1], 0.668 - BIKE_BRAKES[2]) for x in (0.05, 0.017, -0.017, -0.05)], 0.011, 8)
    street.shape("motorbike_brakes", {"BrakeLamp": tail})
    for name, each in BRAKE_LAMPS.items():
        points = bodywork(name)
        for side, called in ((-1, "left"), (1, "right")):
            lit = Pieces()
            for x, y, wide, high in each:
                lamp(lit, points, 1, side * x, y, wide, high, ahead=0.008, about=behind_its_brake_lamps(name, side))
            street.shape(f"{name}_brakes_{called}", {"BrakeLamp": lit})
    for name in LAMPS:
        modeled(street, name, name, more={**lamps(name), **(lifts() if name == "flyer" else {})})


#: How far a tire sinks into the patch it stands on, in meters: it is not as round as its shape is there.
FLATTENED = 0.006


def wheels(street: Street, name, shape, gone=None):
    """The wheels of `shape` on what is at `name`, turned by the meters `gone` at each time code."""
    for key in sorted(k for k in MODELS if k.startswith((f"{shape}@rear", f"{shape}@wheel"))):
        *axle, reach = map(float, MODELS[key][:4])
        steered = tuple(map(float, MODELS[key][4:])) or (0, 0)
        axle[1] = reach - FLATTENED
        wheel = key.split("@")[1]
        turns = {c: (-math.degrees(far / reach), *steered) for c, far in (gone or {0: 0.0}).items()}
        street.moving(f"{name}/{wheel.capitalize()}", f"{shape}_{wheel}", at=axle, turn=turns[0], turns=turns if gone else None)


def rides(street: Street):
    """The motorbike and its rider. Its wheels stay on the road while the rest of it dips onto its fork, and its fork,
    front wheel and bars turn as it is steered."""
    codes = range(0, LAST + 1, 3)
    ways = {c: (lambda x, z: (x, 0.0, z))(*ride.place(c / 60)) for c in codes}
    leans = {c: (0, ride.heading(c / 60), ride.lean(c / 60)) for c in codes}
    street.moving("Rider", at=ways[0], turn=leans[0], places=ways, turns=leans)
    wheels(street, "Rider", "motorbike", {c: ride.rolled(c / 60) for c in codes})
    *rear, _ = map(float, MODELS["motorbike@rear"])
    dips, offs = {}, {}
    for c in range(0, LAST + 1, 2):
        up, nose = ride.stands(c / 60)
        dips[c] = (nose, 0, 0)
        a = math.radians(nose)
        offs[c] = (0, up + rear[1] - rear[1] * math.cos(a) + rear[2] * math.sin(a), rear[2] - rear[1] * math.sin(a) - rear[2] * math.cos(a))
    street.moving("Rider/Body", at=offs[0], turn=dips[0], places=offs, turns=dips)
    street.moving("Rider/Body/Shape", "motorbike")
    brake_lamps(street, "Rider/Body", "motorbike_brakes", "", ride.paces_ridden(), BIKE_BRAKES)
    bending(street, "Rider/Body/Person", "rider", "rider", MODELS["rider@ride@turns"], MODELS["rider@ride@places"].astype("f8"), codes)
    high, back, rake = map(float, MODELS["motorbike@steering"])
    *axle, reach, off = map(float, MODELS["motorbike@front"])
    axle[1] -= FLATTENED
    turned = {c: (0, ride.steered(c / 60), 0) for c in codes}
    for path, shape, up in (("Rider/Body/Bars", "motorbike_bars", 0.0), ("Rider/Fork", "motorbike_fork", off)):
        street.moving(path, at=(0, high + up, back), turn=(rake, 0, 0))
        street.moving(f"{path}/Turned", turn=turned[0], turns=turned)
        street.moving(f"{path}/Turned/Shape", shape)
    spun = {c: (-math.degrees(ride.rolled(c / 60, front=True) / reach), 0, 0) for c in codes}
    street.moving("Rider/Fork/Turned/Front", "motorbike_front", at=axle, turn=spun[0], turns=spun)


#: How each car stands on its springs: how far apart its axles and its wheels are, how high its weight is, how often
#: it swings on them in a second, and how soon that dies down.
SPRUNG = {"sedan": (2.75, 1.5, 0.62, 1.05, 0.27), "taxi": (2.85, 1.55, 0.72, 0.95, 0.24), "sportscar": (2.6, 1.6, 0.42, 2.5, 0.4)}
#: The parts of a car's way: its lane, where it starts, whether it goes away or comes, and its speed at these seconds.
DRIVES = {
    "CarAhead": ("sportscar", -2.6, -21.0, -1, ((0, 2.6), (2.0, 3.9), (4.6, 4.1), (7.6, 0.0), (10.2, 0.0), (12.6, 3.6), (25, 4.2))),
    "CarFarther": ("sedan", -2.5, -44.0, -1, ((0, 3.2), (1.0, 3.2), (3.2, 0.0), (8.9, 0.0), (12.0, 4.4), (25, 4.8))),
    "CarComing": ("taxi", 2.58, -50.0, 1, ((0, 4.0), (7.9, 4.1), (9.7, 0.0), (11.6, 0.0), (13.8, 3.8), (17.0, 5.6), (25, 6.0))),
    "CarComingLater": ("sedan", 2.62, -76.0, 1, ((0, 4.0), (7.2, 4.4), (9.9, 0.0), (16.4, 0.0), (19.2, 4.4), (25, 6.0))),
}  # fmt: skip


def paced(name):
    """How fast the car `name` goes at each of `street_weight.TIMES`, in meters a second."""
    # It holds on its brakes: it stops at once, not little by little.
    return np.maximum(weight.paces(DRIVES[name][4], 0.4) - 0.03, 0.0)


def drive(street: Street, name):
    """A car of `DRIVES` going down the street, and its body rocking on its springs over its wheels."""
    shape, lane, start, ahead, _ = DRIVES[name]
    pace, base = paced(name), SPRUNG[shape][0]
    gone = weight.summed(pace)
    z = start + ahead * gone
    # Nobody holds a lane to the hand. Its way is one of the meters it has gone, so it turns only as it goes.
    x = lane + 0.10 * np.sin(gone * 0.21 + start) + 0.04 * np.sin(gone * 0.53 + 2)
    heading = np.arctan(ahead * (0.021 * np.cos(gone * 0.21 + start) + 0.0212 * np.cos(gone * 0.53 + 2)))
    bend = np.gradient(heading, weight.STEP) / np.maximum(pace, 0.3)
    sprung = weight.Sprung(x, z, ahead, pace, bend, *SPRUNG[shape])
    at = lambda held, c: float(np.interp(c / 60, weight.TIMES, held))
    away = 0.0 if ahead < 0 else 180.0
    codes = range(0, LAST + 1, 5)
    ways, turns = {c: (at(x, c), 0.0, at(z, c)) for c in codes}, {c: (0, away + math.degrees(at(heading, c)), 0) for c in codes}
    street.moving(name, at=ways[0], turn=turns[0], places=ways, turns=turns)
    rocks = range(0, LAST + 1, 4)
    ups, tips = {c: (0, at(sprung.height, c), 0) for c in rocks}, {c: (at(sprung.nose_up, c), 0, at(sprung.right_up, c)) for c in rocks}
    street.moving(f"{name}/Body", at=ups[0], turn=tips[0], places=ups, turns=tips)
    street.moving(f"{name}/Body/Shape", shape)
    for side, called in ((-1, "left"), (1, "right")):
        brake_lamps(street, f"{name}/Body", f"{shape}_brakes_{called}", called.capitalize(), pace, behind_its_brake_lamps(shape, side))
    wheels(street, name, shape, {c: at(gone, c) for c in codes})


def flight(street: Street, name, start, speed, heading, climbs, dives=0.0):
    """A flying car from `start` along the street, about `speed` meters a second, that `climbs` this many meters by the
    end, most of them late, and once past the footbridge `dives` this many. It hangs on its lifts as on long springs:
    it swings past where it is steered, and tips to push itself there."""
    ahead = -1.0 if heading == 0.0 else 1.0
    t = weight.TIMES
    share = np.clip((t - 4.2) / 4.0, 0, 1)
    pace = weight.eased_over(speed * (1 + 0.22 * weight.wandering(int(-start[2]), 0.04, 0.2)), 1.0)
    want = np.stack([start[0] + 0.7 * np.sin(0.35 * t) + 0.25 * weight.wandering(41, 0.05, 0.3), start[1] + 0.18 * weight.wandering(42, 0.08, 0.4) + climbs * (t / 25) ** 3 - dives * share * share * (3 - 2 * share), start[2] + ahead * weight.summed(pace)], 1)
    way = weight.followed(want, 0.3, 0.42)
    going = np.gradient(way, weight.STEP, axis=0)
    pushed = np.stack([weight.eased_over(g, 0.5) for g in np.gradient(going, weight.STEP, axis=0).T], 1)
    # It pushes along where its lifts point: nose down to speed up, and over to the side it is swung to.
    nose = np.degrees(np.arctan2(going[:, 1], speed)) * 0.7 - np.degrees(np.arctan2(ahead * pushed[:, 2], weight.GRAVITY)) + 14 * (t / 25) ** 2 * (climbs > 5)
    over = np.degrees(np.arctan2(ahead * pushed[:, 0], weight.GRAVITY)) * 1.6
    lean = np.stack([weight.followed(nose, 0.7, 0.45), heading + np.degrees(np.arctan2(ahead * going[:, 0], speed)) * 0.6, weight.followed(over, 0.6, 0.4)], 1)
    codes = range(0, LAST + 1, 6)
    ways, turns = {c: way[c * 2] for c in codes}, {c: lean[c * 2] for c in codes}
    street.moving(name, at=ways[0], turn=turns[0], places=ways, turns=turns)
    street.moving(f"{name}/Shape", "flyer")


def blown_papers(street: Street, count=9):
    """Sheets the wind carries down the road ahead of the camera, lifting, turning over and settling."""
    rng = np.random.default_rng(77)
    for i in range(count):
        x, ahead, pace, lift, gust = rng.uniform(-4.5, 4.5), rng.uniform(-16, 1), rng.uniform(1.0, 2.1), rng.uniform(0.15, 0.55), rng.uniform(0.35, 0.8)
        off, spins = rng.uniform(0, 2 * math.pi, 3), rng.uniform(40, 130, 3)

        def aloft(t):
            return max(math.sin(gust * t + off[0]), 0.0) ** 1.5

        def turned(code):
            # It turns over while it is in the air, and slides once it is down.
            t = code / 60
            flown = sum(aloft(k / 10) for k in range(int(t * 10))) / 10
            return (-90 + spins[0] * flown + 8 * math.sin(3 * t + off[1]) * aloft(t), spins[1] * flown + 20 * off[2], spins[2] * flown)

        def way(code):
            t = code / 60
            slid = sum(0.25 + aloft(k / 10) for k in range(int(t * 10))) / 10
            return (x + 0.5 * math.sin(0.6 * t + off[1]), 0.05 + lift * aloft(t) + 0.12 * aloft(t) * math.sin(4 * t), ahead - pace * slid * 1.4)

        codes = range(0, LAST + 1, 6)
        street.moving(f"Blown{i}", at=way(0), turn=turned(0), places={c: way(c) for c in codes}, turns={c: turned(c) for c in codes})
        street.moving(f"Blown{i}/Shape", f"paper_{i % 3}")
