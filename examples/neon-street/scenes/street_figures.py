# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Who and what moves along the neon street: people in long coats, most under umbrellas, a motorbike and
its rider, and cars. Each faces -Z, made of a few smooth bodies, and written as shapes placed many times."""

from __future__ import annotations

import math

import numpy as np
from street_parts import CURB_HEIGHT, Pieces, Street

#: The frames, at 60 a second, the street moves through before it starts again.
LAST = 1500
COATS = {
    "CoatBlack": ((0.012, 0.013, 0.016), 0.34),
    "CoatNavy": ((0.012, 0.022, 0.05), 0.4),
    "CoatRed": ((0.13, 0.012, 0.014), 0.42),
    "CoatSand": ((0.2, 0.14, 0.075), 0.62),
}
UMBRELLAS = {
    "UmbrellaBlack": ((0.01, 0.01, 0.012), 0.22),
    "UmbrellaTeal": ((0.008, 0.075, 0.08), 0.24),
    "UmbrellaRed": ((0.17, 0.01, 0.018), 0.24),
    "UmbrellaClear": ((0.32, 0.36, 0.4), 0.12),
}


def along(rings, sides=20):
    """A smooth body lying along the way ahead: each of `rings` how far ahead and how high it is, half its
    width, half its height and how square it is."""
    return Pieces().loft([((0.0, ahead, high), wide, tall, *more) for ahead, high, wide, tall, *more in rings], sides).moved(turn=(-90, 0, 0))


def ball(at, size, sides=20, rows=10):
    ways = [math.pi * i / rows for i in range(rows + 1)]
    return Pieces().loft([((at[0], at[1] - size[1] * math.cos(w), at[2]), max(size[0] * math.sin(w), 1e-3), max(size[2] * math.sin(w), 1e-3)) for w in ways], sides)


def limb(points, radii, sides=12):
    """A round limb through `points`, as thick at each as `radii` say."""
    held = Pieces()
    for a, b, ra, rb in zip(points, points[1:], radii, radii[1:]):
        a, b = np.asarray(a, "f8"), np.asarray(b, "f8")
        way = b - a
        long = float(np.linalg.norm(way))
        flat = math.hypot(way[0], way[2])
        part = Pieces().loft([((0, 0, 0), ra, ra), ((0, long, 0), rb, rb)], sides, closed=False)
        # Tilted from upright towards +Z, then turned about Y.
        part.moved(turn=(math.degrees(math.atan2(flat, way[1])), math.degrees(math.atan2(way[0], way[2])), 0)).moved(at=a)
        held.add(part)
    for p, r in zip(points, radii):
        held.add(ball(p, (r, r, r), sides, 6))
    return held


def people_shapes(street: Street):
    for name, (color, rough) in {**COATS, **UMBRELLAS}.items():
        street.look(name, color, roughness=rough)
    street.look("Skin", (0.32, 0.17, 0.11), roughness=0.5)
    street.look("Hair", (0.014, 0.011, 0.01), roughness=0.45)
    street.look("Trousers", (0.014, 0.015, 0.02), roughness=0.6)
    street.look("Boots", (0.012, 0.011, 0.011), roughness=0.2)
    street.look("Bag", (0.05, 0.028, 0.014), roughness=0.4)
    for coat in COATS:
        for hooded in (False, True):
            body = Pieces().loft([
                ((0, 0.50, 0.02), 0.255, 0.20), ((0, 0.70, 0.015), 0.24, 0.18), ((0, 0.98, 0.0), 0.195, 0.145), ((0, 1.10, 0.0), 0.18, 0.13),
                ((0, 1.26, 0.0), 0.205, 0.14, 2.3), ((0, 1.38, 0.0), 0.222, 0.128, 2.5), ((0, 1.445, 0.005), 0.19, 0.105, 2.4),
                ((0, 1.485, 0.0), 0.10, 0.085), ((0, 1.545, -0.005), 0.078, 0.082),
            ], 28)
            # One arm holds an umbrella up ahead, the other hangs.
            body.add(limb([(0.205, 1.385, 0), (0.25, 1.13, -0.06), (0.13, 1.19, -0.27)], [0.067, 0.058, 0.045]))
            body.add(limb([(-0.205, 1.385, 0), (-0.27, 1.12, 0.03), (-0.275, 0.88, -0.03)], [0.067, 0.056, 0.045]))
            parts = {coat: body}
            skin = ball((-0.277, 0.83, -0.035), (0.032, 0.055, 0.042), 10, 6).add(ball((0.12, 1.2, -0.31), (0.042, 0.045, 0.045), 10, 6))
            skin.add(ball((0, 1.64, -0.02), (0.075, 0.115, 0.093)))
            if hooded:
                body.add(ball((0, 1.655, 0.018), (0.112, 0.15, 0.115)))
            else:
                parts["Hair"] = ball((0, 1.675, 0.012), (0.087, 0.105, 0.098)).add(ball((0, 1.6, 0.045), (0.07, 0.09, 0.055)))
                parts["Bag"] = Pieces().loft([((0.02, 0.96, 0.21), 0.15, 0.06, 5), ((0.02, 1.0, 0.215), 0.155, 0.075, 5), ((0.02, 1.26, 0.2), 0.15, 0.07, 5), ((0.02, 1.36, 0.17), 0.11, 0.04, 3)], 24)
            parts["Skin"] = skin
            street.shape(f"person_{coat[4:].lower()}{'_hooded' if hooded else ''}", parts)
    street.shape("thigh", {"Trousers": limb([(0, 0, 0), (0, -0.43, 0)], [0.085, 0.062])})
    boot = limb([(0, -0.18, 0.005), (0, -0.40, 0.012)], [0.066, 0.05]).add(
        Pieces().loft([((0, -0.465, -0.045), 0.05, 0.135, 2.6), ((0, -0.43, -0.045), 0.052, 0.138, 2.6), ((0, -0.40, -0.03), 0.047, 0.11, 2.4), ((0, -0.35, 0.0), 0.045, 0.055)], 18))
    street.shape("shin", {"Trousers": limb([(0, 0, 0), (0, -0.22, 0.005)], [0.062, 0.058]), "Boots": boot})
    for umbrella in UMBRELLAS:
        canopy, metal, center = Pieces(), Pieces(), (0.12, -0.24)
        rows = [(0.0, 2.20), (0.2, 2.17), (0.38, 2.09), (0.52, 1.98), (0.60, 1.88)]
        for i in range(8):
            a, b = 2 * math.pi * i / 8, 2 * math.pi * (i + 1) / 8
            for (r0, y0), (r1, y1) in zip(rows, rows[1:]):
                p = lambda r, t, y: (center[0] + r * math.cos(t), y, center[1] + r * math.sin(t))
                canopy.face(p(r0, a, y0), p(r0, b, y0), p(r1, b, y1), p(r1, a, y1))
            metal.tube([(center[0] + r * math.cos(a), y - 0.006, center[1] + r * math.sin(a)) for r, y in rows], 0.0035, 5)
        metal.tube([(center[0], 1.05, center[1] - 0.06), (center[0], 1.6, center[1] - 0.03), (center[0], 2.27, center[1])], 0.007, 7)
        street.shape(umbrella.lower(), {umbrella: canopy, "Metal": metal})


def person(street: Street, name, coat, umbrella, start, heading, speed, height=1.0, first=0.0):
    """Someone who walks from `start`, x and z, `heading` degrees about Y from -Z, `speed` meters a second,
    their first step `first` of a stride along."""
    a = math.radians(heading)
    ground = CURB_HEIGHT if abs(start[0]) > 6.0 and abs(start[0] - math.sin(a) * speed * 25) > 6.0 else 0.01
    at = np.array([start[0], ground + 0.895 * height - 0.895, start[1]])
    ahead = np.array([-math.sin(a), 0, -math.cos(a)])
    stride = 1.36 * height
    turns = 2 * math.pi * speed / 60 / stride

    def way(code):
        walked = turns * code + 2 * math.pi * first
        return at + ahead * speed * code / 60 + np.array([0, 0.018 * math.cos(2 * walked) - 0.012, 0])

    codes = range(0, LAST + 1, 6)
    street.moving(name, at=way(0), turn=(0, heading, 0), places={c: way(c) for c in codes})
    street.moving(f"{name}/Body", coat)
    if umbrella:
        street.moving(f"{name}/Umbrella", umbrella)
    for side, x, behind in (("Left", -0.09, 0.0), ("Right", 0.09, math.pi)):
        def hip(c):
            return (24 * math.sin(turns * c + 2 * math.pi * first + behind) + 3, 0, 0)

        def knee(c):
            walked = turns * c + 2 * math.pi * first + behind
            return (-(8 + 50 * max(math.sin(walked - 1.15 + math.pi / 2), 0) ** 2 * (1 if math.cos(walked) > -0.2 else 0.4)), 0, 0)

        street.moving(f"{name}/{side}", at=(x, 0.895, 0), turn=hip(0), turns={c: hip(c) for c in codes})
        street.moving(f"{name}/{side}/Thigh", "thigh")
        street.moving(f"{name}/{side}/Shin", None, at=(0, -0.43, 0), turn=knee(0), turns={c: knee(c) for c in codes})
        street.moving(f"{name}/{side}/Shin/Boot", "shin")


def wheel(radius, thick, wide=1.0):
    """A tire standing along the way ahead, its axle across."""
    around = np.linspace(0, 2 * math.pi, 33)
    held = Pieces().tube([(0, radius * math.cos(t), radius * math.sin(t)) for t in around], thick, 12)
    if wide != 1.0:
        held.points = [p * np.array([wide, 1, 1]) for p in held.points]
    return held


def vehicle_shapes(street: Street):
    street.look("Rubber", (0.012, 0.012, 0.013), roughness=0.55)
    street.look("BikePaint", (0.02, 0.022, 0.026), roughness=0.16, metallic=0.3)
    street.look("BikeAccent", (0.36, 0.03, 0.012), roughness=0.2)
    street.look("Leather", (0.02, 0.026, 0.03), roughness=0.36)
    street.look("LeatherWorn", (0.16, 0.09, 0.045), roughness=0.44)
    street.look("TailLamp", (0.05, 0.0, 0.0), emissive=(34.0, 1.3, 0.7))
    street.look("HeadLamp", (0.5, 0.5, 0.5), emissive=(20.0, 22.0, 26.0))
    street.look("Stripe", (0.02, 0.02, 0.02), emissive=(0.2, 5.0, 6.0))
    street.look("CarGlass", (0.008, 0.01, 0.012), roughness=0.04, ior=1.52)
    for name, color in (("CarBlack", (0.012, 0.013, 0.016)), ("CarSilver", (0.3, 0.31, 0.33)), ("CarRed", (0.2, 0.008, 0.01)), ("CarYellow", (0.42, 0.24, 0.015))):
        street.look(name, color, roughness=0.14, metallic=0.25)
    paint = along([(-0.98, 0.86, 0.02, 0.012), (-0.86, 0.86, 0.075, 0.035), (-0.55, 0.80, 0.115, 0.07, 2.6), (-0.2, 0.76, 0.13, 0.09, 2.6), (0.1, 0.84, 0.15, 0.13, 2.4),
                   (0.42, 0.87, 0.14, 0.12), (0.62, 0.86, 0.17, 0.15, 2.4), (0.85, 0.80, 0.12, 0.11), (1.0, 0.72, 0.03, 0.03)], 26)
    paint.add(along([(-0.35, 0.45, 0.1, 0.08, 3), (-0.2, 0.44, 0.16, 0.17, 3), (0.3, 0.46, 0.17, 0.2, 3), (0.5, 0.5, 0.1, 0.1, 3)], 20))
    metal = limb([(0.13, 0.36, 0.72), (0.13, 0.42, 0.2)], [0.03, 0.045]).add(limb([(-0.13, 0.36, 0.72), (-0.13, 0.42, 0.2)], [0.03, 0.045]))
    for side in (-1, 1):
        metal.add(limb([(side * 0.12, 0.33, -0.78), (side * 0.13, 0.98, -0.52)], [0.028, 0.028]))
        metal.add(limb([(side * 0.1, 0.98, -0.52), (side * 0.36, 1.0, -0.4)], [0.017, 0.017]))
        metal.add(limb([(side * 0.17, 0.34, 0.1), (side * 0.2, 0.5, 0.98)], [0.045, 0.06], 16))
        metal.add(limb([(side * 0.36, 1.0, -0.45), (side * 0.42, 1.14, -0.5)], [0.007, 0.007], 6)).add(ball((side * 0.44, 1.17, -0.5), (0.055, 0.035, 0.012), 14, 6))
    rubber = wheel(0.25, 0.082, 1.15).moved(at=(0, 0.33, 0.74)).add(wheel(0.265, 0.062).moved(at=(0, 0.33, -0.79)))
    rims = Pieces()
    for z, r in ((0.74, 0.21), (-0.79, 0.23)):
        rims.add(wheel(r, 0.022).moved(at=(0, 0.33, z)))
        for i in range(7):
            t = 2 * math.pi * i / 7
            rims.add(limb([(0, 0.33, z), (0, 0.33 + r * math.cos(t), z + r * math.sin(t))], [0.022, 0.013], 6))
    accent = along([(-0.92, 0.905, 0.04, 0.008), (-0.6, 0.875, 0.09, 0.012), (-0.35, 0.86, 0.1, 0.012)], 14).add(wheel(0.225, 0.008).moved(at=(0.045, 0.33, 0.74)))
    tail, stripe, head = Pieces(), Pieces(), Pieces()
    tail.box((-0.085, 0.845, 0.955), (0.085, 0.872, 0.985))
    tail.box((-0.02, 0.60, 0.985), (0.02, 0.615, 0.995))
    stripe.tube([(0.045 * math.cos(t) * 0, 0.33 + 0.19 * math.cos(t), 0.74 + 0.19 * math.sin(t)) for t in np.linspace(0, 2 * math.pi, 33)], 0.006, 6)
    head.add(ball((0, 0.80, -0.985), (0.075, 0.03, 0.03), 14, 6))
    # The rider, leaning ahead to the grips.
    jacket = Pieces().loft([((0, 0, 0), 0.165, 0.125, 2.4), ((0, 0.14, 0), 0.165, 0.125, 2.4), ((0, 0.34, -0.005), 0.205, 0.135, 2.4), ((0, 0.46, -0.01), 0.222, 0.13, 2.6), ((0, 0.535, -0.015), 0.17, 0.1, 2.3), ((0, 0.60, -0.02), 0.075, 0.075)], 28)
    jacket.moved(turn=(-27, 0, 0)).moved(at=(0, 0.86, 0.33))
    shoulder = 0.86 + 0.47 * math.cos(math.radians(27)), 0.33 - 0.47 * math.sin(math.radians(27))
    for side in (-1, 1):
        jacket.add(limb([(side * 0.205, shoulder[0], shoulder[1]), (side * 0.37, 1.1, -0.12), (side * 0.34, 1.01, -0.37)], [0.074, 0.06, 0.046]))
    legs, boots, gloves = Pieces(), Pieces(), Pieces()
    for side in (-1, 1):
        legs.add(limb([(side * 0.095, 0.85, 0.32), (side * 0.25, 0.79, -0.1), (side * 0.235, 0.42, 0.18)], [0.1, 0.075, 0.055]))
        boots.add(limb([(side * 0.235, 0.52, 0.10), (side * 0.235, 0.36, 0.22)], [0.066, 0.058]))
        boots.add(limb([(side * 0.235, 0.32, 0.25), (side * 0.24, 0.31, 0.06)], [0.05, 0.042]))
        gloves.add(ball((side * 0.35, 1.01, -0.41), (0.055, 0.045, 0.05), 12, 6))
    panel = Pieces().loft([((0, 0.20, 0.018), 0.15, 0.125, 2.4), ((0, 0.34, 0.012), 0.185, 0.135, 2.4), ((0, 0.45, 0.004), 0.195, 0.132, 2.6)], 28, closed=False).moved(turn=(-27, 0, 0)).moved(at=(0, 0.86, 0.33))
    top = 0.86 + 0.72 * math.cos(math.radians(24)), 0.33 - 0.72 * math.sin(math.radians(24))
    helmet = ball((0, top[0], top[1]), (0.128, 0.148, 0.155), 28, 14)
    visor = ball((0, top[0] + 0.012, top[1] - 0.03), (0.121, 0.07, 0.14), 24, 10)
    glow = Pieces().tube([(0.129 * math.sin(t), top[0] + 0.045, top[1] + 0.02 + 0.146 * math.cos(t)) for t in np.linspace(-0.9, 0.9, 12)], 0.0045, 6)
    street.shape("motorbike", {
        "BikePaint": paint.add(helmet), "Metal": metal.add(rims), "Rubber": rubber, "BikeAccent": accent, "TailLamp": tail, "Stripe": stripe.add(glow), "HeadLamp": head,
        "Leather": jacket, "LeatherWorn": panel, "Trousers": legs, "Boots": boots.add(gloves), "CarGlass": visor,
    })
    for name in ("CarBlack", "CarSilver", "CarRed", "CarYellow"):
        body = along([(-2.24, 0.62, 0.72, 0.14, 4), (-2.18, 0.60, 0.84, 0.24, 5), (-1.7, 0.62, 0.90, 0.30, 5), (-0.6, 0.59, 0.92, 0.30, 5), (0.7, 0.57, 0.92, 0.29, 5), (1.7, 0.52, 0.90, 0.25, 5), (2.12, 0.48, 0.82, 0.19, 4), (2.24, 0.45, 0.70, 0.10, 4)], 36)
        roof = along([(-1.72, 0.90, 0.68, 0.02, 4), (-0.95, 1.12, 0.62, 0.26, 4), (-0.5, 1.16, 0.625, 0.27, 4), (0.35, 1.14, 0.62, 0.26, 4), (1.15, 0.88, 0.68, 0.02, 4)], 32)
        cap = along([(-0.98, 1.375, 0.45, 0.012, 3), (-0.5, 1.425, 0.53, 0.018, 3), (0.2, 1.40, 0.51, 0.016, 3), (0.42, 1.365, 0.45, 0.01, 3)], 28)
        tires, hubs, tails, heads = Pieces(), Pieces(), Pieces(), Pieces()
        for x in (-0.8, 0.8):
            for z in (-1.38, 1.36):
                tires.add(wheel(0.235, 0.1, 1.05).moved(at=(x, 0.335, z)))
                hubs.add(limb([(x - 0.07, 0.335, z), (x + 0.07, 0.335, z)], [0.19, 0.19], 18))
        tails.box((-0.70, 0.70, 2.215), (0.70, 0.725, 2.26))
        for side in (-1, 1):
            tails.box((side * 0.6 - 0.14, 0.64, 2.2), (side * 0.6 + 0.14, 0.70, 2.25))
            heads.box((side * 0.6 - 0.15, 0.50, -2.25), (side * 0.6 + 0.15, 0.56, -2.2))
        street.shape(name.lower(), {name: body.add(cap), "CarGlass": roof, "Rubber": tires, "Metal": hubs, "TailLamp": tails, "HeadLamp": heads})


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
