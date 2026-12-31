# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Who and what moves along the neon street: people, some under umbrellas, a motorbike and its rider,
cars, flying cars and paper in the wind. Their bodies are downloaded models, posed by `street_models_in_blender.py`. Each
faces -Z and is written as shapes placed many times."""

from __future__ import annotations

import math

import numpy as np
from street_parts import CURB_HEIGHT, HERE, Pieces, Street, mesh

#: The frames, at 60 a second, the street moves through before it starts again.
LAST = 1500
#: The arrays `street_models_in_blender.py` writes, by their names.
MODELS: dict[str, np.ndarray] = {}
#: The bodies of a knee, by how much of its bend each turns with.
KNEES = (0.25, 0.5, 0.75)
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
GLOWS = {"Suit": 5.0, "Bike11": 9.0, "Bike12": 9.0, "Bike6": 14.0, "Bike7": 40.0, "RunnerMask": 5.0, "RunnerJacket": 2.0, "RunnerLegs": 3.5, "SportsCar": 14.0, "Flyer": 16.0}


class Body:
    """Triangles that share one look."""

    def __init__(self, points, faces, st, ways):
        self.held = points, faces, st, ways

    def write(self, stage, path, look):
        mesh(stage, path, *self.held[:3], look, self.held[3])


def bodies(name):
    """The bodies of the shape `name`, by look."""
    held: dict[str, list] = {}
    for key in MODELS:
        shape, _, rest = key.partition("|")
        if shape == name and rest.endswith("|points"):
            at = key.removesuffix("points")
            held.setdefault(rest.split("|")[0], []).append([MODELS[at + kind] for kind in ("points", "faces", "st", "ways")])
    joined = {}
    for look, each in held.items():
        starts = np.cumsum([0] + [len(b[0]) for b in each])
        points = np.concatenate([b[0] for b in each])
        # A model's part this shape shows nothing of is folded to a point.
        if np.ptp(points, axis=0).max() == 0:
            continue
        joined[look] = Body(points, np.concatenate([b[1] + s for b, s in zip(each, starts)]), *(np.concatenate([b[i] for b in each]) for i in (2, 3)))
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


def modeled(street: Street, shape, name, wearing=None, more=None):
    parts = {}
    for look, body in bodies(name).items():
        if look not in street.looks:
            pictured(street, look)
        worn = (wearing or {}).get(look, look)
        pictured(street, look, worn)
        parts[worn] = body
    street.shape(shape, {**parts, **(more or {})})


def people_shapes(street: Street):
    MODELS.update(np.load(street.downloads / "models.npz"))
    for name, (color, rough) in UMBRELLAS.items():
        street.look(name, color, roughness=rough)
    legs = {name.split("|")[0] for name in MODELS}
    for shape, (name, wearing) in PEOPLE.items():
        modeled(street, f"{shape}_body", f"{name}_body", wearing)
    for name in {name for name, _ in PEOPLE.values()}:
        for part in sorted(each for each in legs if each.startswith(f"{name}_") and not each.endswith("_body")):
            modeled(street, part, part)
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
        street.shape(umbrella.lower(), {umbrella: canopy, "Metal": metal})


def person(street: Street, name, who, umbrella, start, heading, speed, height=1.0, first=0.0):
    """Someone who walks from `start`, x and z, `heading` degrees about Y from -Z, `speed` meters a second,
    their first step `first` of a stride along."""
    model = PEOPLE[who][0]
    a = math.radians(heading)
    ground = CURB_HEIGHT if abs(start[0]) > 6.0 and abs(start[0] - math.sin(a) * speed * 25) > 6.0 else 0.01
    at = np.array([start[0], ground, start[1]])
    ahead = np.array([-math.sin(a), 0, -math.cos(a)])
    stride = 1.32 * height
    turns = 2 * math.pi * speed / 60 / stride

    def way(code):
        walked = turns * code + 2 * math.pi * first
        return at + ahead * speed * code / 60 + np.array([0, 0.018 * math.cos(2 * walked) - 0.012, 0])

    codes = range(0, LAST + 1, 6)
    street.moving(name, at=way(0), turn=(0, heading, 0), places={c: way(c) for c in codes})
    if height != 1.0:
        street.sized(name, height)

    def swung(c, by):
        return (0, by * math.sin(turns * c + 2 * math.pi * first), 0)

    street.moving(f"{name}/Body", f"{who}_body", turn=swung(0, 3.5), turns={c: swung(c, 3.5) for c in codes})
    if umbrella:
        hand = MODELS[f"{model}@hand"]
        street.moving(f"{name}/Umbrella", umbrella, at=(hand[0] - 0.12, 0, 0))
    for side, s in (("Left", "l"), ("Right", "r")):
        hip_at, knee_at, foot_at = (MODELS[f"{model}@{s}_{joint}"].astype("f8") for joint in ("leg", "knee", "foot"))
        behind = 0.0 if s == "l" else math.pi

        def hip(c, share=1.0):
            return (share * (24 * math.sin(turns * c + 2 * math.pi * first + behind) + 3), 0, 0)

        def knee(c, share=1.0):
            walked = turns * c + 2 * math.pi * first + behind
            return (-share * (8 + 50 * max(math.sin(walked - 1.15 + math.pi / 2), 0) ** 2 * (1 if math.cos(walked) > -0.2 else 0.4)), 0, 0)

        def foot(c):
            return (-0.7 * (hip(c)[0] + knee(c)[0]), 0, 0)

        street.moving(f"{name}/{side}Hip", f"{model}_hip_{s}", at=hip_at, turn=hip(0, 0.5), turns={c: hip(c, 0.5) for c in codes})
        street.moving(f"{name}/{side}", at=hip_at, turn=hip(0), turns={c: hip(c) for c in codes})
        street.moving(f"{name}/{side}/Thigh", f"{model}_thigh_{s}")
        for i, share in enumerate(KNEES):
            street.moving(f"{name}/{side}/Knee{i}", f"{model}_knee{i}_{s}", at=knee_at - hip_at, turn=knee(0, share), turns={c: knee(c, share) for c in codes})
        street.moving(f"{name}/{side}/Shin", at=knee_at - hip_at, turn=knee(0), turns={c: knee(c) for c in codes})
        street.moving(f"{name}/{side}/Shin/Leg", f"{model}_shin_{s}")
        street.moving(f"{name}/{side}/Shin/Foot", f"{model}_foot_{s}", at=foot_at - knee_at, turn=foot(0), turns={c: foot(c) for c in codes})


#: Each car's lamps: which end, their look, and each lamp's middle, x and y, and half its width and height.
LAMPS = {
    "sportscar": [(-1, "HeadLamp", 0.58, 0.505, 0.13, 0.018)],
    "sedan": [(-1, "HeadLamp", 0.635, 0.63, 0.048, 0.045), (-1, "HeadLamp", 0.51, 0.63, 0.048, 0.045), (1, "TailLamp", 0.42, 0.665, 0.12, 0.05)],
    "taxi": [(-1, "HeadLamp", 0.76, 0.925, 0.055, 0.055), (-1, "HeadLamp", 0.62, 0.925, 0.055, 0.055), (1, "TailLamp", 0.765, 0.89, 0.03, 0.03), (1, "TailLamp", 0.765, 0.69, 0.03, 0.03)],
    "flyer": [(-1, "HeadLamp", 0.42, 0.42, 0.05, 0.05), (1, "TailLamp", 0.12, 0.5, 0.09, 0.02)],
}  # fmt: skip


def lamps(name):
    """The lit lamps of the car `name`, just ahead of its bodywork."""
    points = np.concatenate([body.held[0] for body in bodies(name).values()])
    lit: dict[str, Pieces] = {}
    for end, look, x, y, wide, high in LAMPS[name]:
        for side in (-1, 1):
            near = (np.abs(points[:, 0] - side * x) < wide + 0.04) & (np.abs(points[:, 1] - y) < high + 0.04) & (points[:, 2] * end > 1.0)
            out = end * float(np.max(points[near, 2] * end)) + end * 0.004
            sides = 4 if wide > high * 1.3 else 20
            around = [2 * math.pi * (i + 0.5) / sides for i in range(sides)]
            grown = math.sqrt(2) if sides == 4 else 1.0
            rim = [(side * x + grown * wide * math.cos(t), y + grown * high * math.sin(t), out) for t in around]
            back = [(p[0], p[1], out - end * 0.05) for p in rim]
            middle = (side * x, y, out)
            for i in range(sides):
                j = (i + 1) % sides
                lit.setdefault(look, Pieces()).face(middle, rim[i], rim[j], middle)
                lit[look].face(rim[i], rim[j], back[j], back[i])
    return lit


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
    street.look("TailLamp", (0.05, 0.0, 0.0), emissive=(34.0, 1.3, 0.7))
    street.look("HeadLamp", (0.5, 0.5, 0.5), emissive=(20.0, 22.0, 26.0))
    street.look("CarGlass", (0.008, 0.01, 0.012), roughness=0.04, ior=1.52)
    # Its tail light, lit along the edge of its seat.
    tail = Pieces()
    tail.tube([(0.075, 0.955, 0.60), (0.045, 0.94, 0.668), (-0.045, 0.94, 0.668), (-0.075, 0.955, 0.60)], 0.008, 8)
    modeled(street, "motorbike", "motorbike", more={"TailLamp": tail})
    modeled(street, "rider", "rider", {"Streetwear": "StreetwearRider"})
    for name in LAMPS:
        modeled(street, name, name, more={**lamps(name), **(lifts() if name == "flyer" else {})})


def drive(street: Street, name, shape, x, start, speed, heading=0.0, sway=0.0):
    """`shape` driving from `start` along the street, `speed` meters a second, away from the camera at a
    `heading` of 0 and towards it at 180, moved aside and leaning by `sway`."""
    ahead = -1.0 if heading == 0.0 else 1.0

    def way(code):
        t = 2 * math.pi * 2 * code / LAST
        return (x + sway * math.sin(t), 0.0, start + ahead * speed * code / 60)

    def lean(code):
        t = 2 * math.pi * 2 * code / LAST
        return (0, heading - 6 * sway * math.cos(t), 14 * sway * math.sin(t))

    codes = range(0, LAST + 1, 15) if sway else (0, LAST)
    street.moving(name, at=way(0), turn=lean(0), places={c: way(c) for c in codes}, turns={c: lean(c) for c in codes} if sway else None)
    street.moving(f"{name}/Shape", shape)


def flight(street: Street, name, start, speed, heading, climbs, dives=0.0):
    """A flying car from `start` along the street, `speed` meters a second, dipping and rolling a little,
    that `climbs` this many meters by the end, most of them late, and once past the footbridge `dives` this many."""
    ahead = -1.0 if heading == 0.0 else 1.0

    def dived(t):
        share = min(max((t - 4.2) / 4.0, 0.0), 1.0)
        return dives * share * share * (3 - 2 * share), dives * 6 * share * (1 - share) / 4.0

    def way(code):
        t = code / 60
        return (start[0] + 0.7 * math.sin(0.35 * t), start[1] + 0.22 * math.sin(0.9 * t) + climbs * (t / 25) ** 3 - dived(t)[0], start[2] + ahead * speed * t)

    def lean(code):
        t = code / 60
        return (1.6 * math.sin(0.9 * t + 1.2) + 14 * (t / 25) ** 2 * (climbs > 5) - math.degrees(math.atan2(dived(t)[1], speed)), heading - 1.5 * math.cos(0.35 * t), -5.0 * math.cos(0.35 * t) + 1.2 * math.sin(1.7 * t))

    codes = range(0, LAST + 1, 10)
    street.moving(name, at=way(0), turn=lean(0), places={c: way(c) for c in codes}, turns={c: lean(c) for c in codes})
    street.moving(f"{name}/Shape", "flyer")


def blown_papers(street: Street, count=9):
    """Sheets the wind carries down the road ahead of the camera, lifting, turning over and settling."""
    rng = np.random.default_rng(77)
    for i in range(count):
        x, ahead, pace, lift, gust = rng.uniform(-4.5, 4.5), rng.uniform(-16, 1), rng.uniform(1.0, 2.1), rng.uniform(0.3, 1.7), rng.uniform(0.35, 0.8)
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
        street.moving(f"Blown{i}", f"paper_{i % 3}", at=way(0), turn=turned(0), places={c: way(c) for c in codes}, turns={c: turned(c) for c in codes})
