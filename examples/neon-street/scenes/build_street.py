# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Builds `neon_street.usda`, its props and its textures from Poly Haven's models and materials.

    python build_street.py DOWNLOADED

`DOWNLOADED` holds each model as `p/NAME/NAME.gltf` and each material's pictures as `t/NAME_Diffuse.jpg`,
`_nor_gl.jpg` and `_Rough.jpg`, from https://polyhaven.com (CREDITS.md names them). It needs `usd-core`,
`numpy` and `Pillow`, and the IPA Gothic and Inter fonts for the signs' words. Meters, Y up; the street
runs along -Z between two rows of buildings, its road at Y 0."""

from __future__ import annotations

import math
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter
from pxr import Gf, UsdGeom, UsdLux, UsdShade
import street_ride as ride
from street_figures import DRIVES, LAST, blown_papers, drive, flight, people_shapes, person, rides, switched, vehicle_shapes, wheels
from street_life import (
    BAY,
    FLOOR,
    SHOP,
    WALLS,
    bicycle,
    life,
    packages,
    papers,
    shops,
    shutters,
    soft_shapes,
    stands,
    weathered_wall,
)
from street_life import place as at_front
from street_materials import dress_the_street
from street_sounds import sound
from street_parts import (
    CURB,
    CURB_HEIGHT,
    FAR,
    HERE,
    JAPANESE,
    LEFT,
    NEAR,
    RIGHT,
    Pieces,
    Prop,
    Street,
    lettering,
    mesh,
    noise,
    rounded,
    save,
    sign_picture,
    smooth,
    wet_ground,
    words,
)  # fmt: skip

PINK, CYAN, AMBER, WHITE, VIOLET, RED = (1, 0.13, 0.45), (0.1, 0.85, 1), (1, 0.55, 0.1), (0.95, 0.97, 1), (0.5, 0.2, 1), (1, 0.08, 0.1)


def of_255(color):
    return tuple(int(255 * v) for v in color)


#: Where the road has sunk and rain stands, x and z, and how far across and along.
HOLLOWS = ((1.9, 1.0, 2.3, 1.9), (-2.4, -3.4, 1.9, 2.0), (2.3, -6.2, 2.1, 1.5), (-0.6, -11.5, 2.6, 1.5), (2.2, -16.0, 1.9, 2.1), (-1.9, -20.0, 2.0, 1.9), (1.2, -24.5, 2.5, 1.7),
           (-1.4, -29.5, 2.2, 1.9), (2.4, -33.5, 1.9, 2.0), (0.2, -38.0, 2.6, 1.6), (-2.2, -42.5, 1.9, 2.1), (1.8, -46.5, 2.2, 1.8),
           (-2.9, -51.0, 1.9, 1.9), (2.4, -55.5, 1.9, 2.0), (-2.8, -60.0, 1.9, 2.1), (2.2, -64.5, 1.9, 1.8), (0.3, -69.0, 2.6, 1.6), (-2.0, -73.5, 2.1, 2.0),
           (1.6, -78.0, 2.3, 1.7), (-1.2, -82.5, 2.2, 1.9), (2.3, -87.0, 1.9, 2.0), (-0.4, -91.5, 2.6, 1.6), (1.9, -96.0, 2.1, 1.9))  # fmt: skip


def road_places(shape, start: float, per_meter: float):
    """The x and z of each texel of a length of road that starts at `start`."""
    # Row 0 is the far end's: the pictures' rows run toward the camera from the top.
    z = start - (np.arange(shape[0])[::-1] + 0.5) / per_meter
    x = (np.arange(shape[1]) + 0.5) / per_meter - CURB
    return np.meshgrid(z, x, indexing="ij")[::-1]


def road_hollows(start: float):
    def hollows(shape, per_meter):
        x, z = road_places(shape, start, per_meter)
        return sum(2.6 * np.exp(-(((x - at_x) / wide) ** 2 + ((z - at_z) / long) ** 2) ** 2) for at_x, at_z, wide, long in HOLLOWS)

    return hollows


def road_paint(start: float):
    """What paints the road's worn lines on a length of it that starts at `start`."""

    def paint(color, per_meter):
        x, z = road_places(color.shape[:2], start, per_meter)
        lines = (np.abs(np.abs(x) - 0.12) < 0.055) | (np.abs(np.abs(x) - (CURB - 0.35)) < 0.05)
        lines |= (np.abs(np.abs(x) - 3.0) < 0.06) & (np.mod(z, 6.0) < 2.6)
        crossing = (z < -7.0) & (z > -10.5)
        lines = np.where(crossing, (np.mod(x + 0.25, 1.0) < 0.5) & (np.abs(x) < CURB - 0.5), lines)
        lines |= (z > -6.3) & (z < -5.95) & (np.abs(x) < CURB - 0.5) & (x > 0)
        worn = smooth(0.36, 0.52, noise(color.shape[:2], 14, 77, 6)) * smooth(0.2, 0.42, noise(color.shape[:2], 60, 78, 4))
        held = (lines * worn * 0.86)[..., None]
        return color * (1 - held) + np.array([0.80, 0.79, 0.74], "f4") * (0.75 + 0.25 * color.mean(2, keepdims=True)) * held

    return paint


def ground(street: Street):
    for name, start, end, per_meter, wetness, seed in (("RoadNear", NEAR, -8.0, 150, 0.44, 5), ("RoadMiddle", -8.0, -48.0, 100, 0.46, 9), ("RoadFar", -48.0, FAR - 8, 100, 0.46, 13)):
        wide = 2 * CURB
        color, rough, normal = wet_ground(street.downloads, name.lower(), "asphalt_02", wide, start - end, per_meter, 2.4, wetness, seed, 3.6, road_paint(start), road_hollows(start))
        street.look(name, color, roughness=(rough, "r"), normal=normal, ior=1.33)
        nx, nz = 6, 18
        xs, zs = np.linspace(-CURB, CURB, nx + 1), np.linspace(start, end, nz + 1)
        points = [(x, 0.0, z) for z in zs for x in xs]
        st = [((x + CURB) / wide, 1 - (z - end) / (start - end)) for z in zs for x in xs]
        faces = [[j * (nx + 1) + i, (j + 1) * (nx + 1) + i, (j + 1) * (nx + 1) + i + 1, j * (nx + 1) + i + 1] for j in range(nz) for i in range(nx)]
        mesh(street.stage, f"/Street/Ground/{name}", points, faces, st, f"/Street/Looks/{name}")
    long = 13.5
    color, rough, normal = wet_ground(street.downloads, "pavement", "concrete_pavement", 6.0, long, 130, 1.5, 0.22, 21)
    street.look("Pavement", color, roughness=(rough, "r"), normal=normal, ior=1.33)
    pavement = Pieces()
    for side in (-1, 1):
        a, b, u = side * CURB, side * 11.0, (0.0, 0.83)
        for i in range(math.ceil((NEAR - FAR + 8) / long)):
            z = NEAR - i * long
            corners = [(a, CURB_HEIGHT, z), (b, CURB_HEIGHT, z), (b, CURB_HEIGHT, z - long), (a, CURB_HEIGHT, z - long)]
            pavement.face(*(corners if side > 0 else corners[::-1]), [(u[0], 0), (u[1], 0), (u[1], 1), (u[0], 1)][:: 1 if side > 0 else -1])
        low, high = sorted((side * CURB, side * (CURB + 0.2)))
        street.of("Concrete").box((low, -0.05, FAR - 8), (high, CURB_HEIGHT + 0.006, NEAR))
    pavement.write(street.stage, "/Street/Ground/Pavement", "/Street/Looks/Pavement")
    for x, z, turn in ((1.75, 4.4, 20), (-2.9, -3.2, 70), (3.4, -15.0, 10), (-1.2, -24.0, 40), (2.3, -37.0, 15)):
        street.prop("water_manhole_cover", "manhole", (x, 0.0, z), turn)


def window_pictures(street: Street):
    """What shows behind the windows: rooms with their blinds, curtains, plants, people and televisions."""
    rng = np.random.default_rng(3)
    h, w = 384, 512
    up, across = np.linspace(1, 0, h)[:, None], np.linspace(0, 1, w)[None, :]
    rooms = {
        "WindowWarm": ((1.0, 0.66, 0.32), 1.5, "curtains"), "WindowPale": ((0.95, 0.92, 0.62), 1.2, "person"), "WindowCold": ((0.4, 0.78, 0.95), 0.9, "blinds"),
        "WindowDark": ((0.10, 0.15, 0.22), 0.05, "curtains"), "WindowTv": ((0.25, 0.45, 1.0), 1.1, "tv"), "WindowRed": ((1.0, 0.22, 0.14), 1.0, "drawn"), "WindowPlants": ((1.0, 0.80, 0.50), 1.3, "plants"),
    }  # fmt: skip
    for name, (light, glow, inside) in rooms.items():
        held = np.ones((h, w, 3), "f4") * np.array(light, "f4") * (0.4 + 0.6 * up**1.5)[..., None]
        for _ in range(12):
            x, y, a, b = rng.integers(0, w), rng.integers(h // 3, h), rng.integers(20, 90), rng.integers(60, 260)
            held[y:y + b, x:x + a] *= rng.uniform(0.1, 0.6)
        folds = 0.35 + 0.15 * np.sin(across * 190)
        if inside in ("curtains", "person"):
            held *= np.where((across < 0.17) | (across > 0.86), folds, 1.0)[..., None]
        if inside == "drawn":
            held = np.ones((h, w, 3), "f4") * np.array(light, "f4") * (0.5 + 0.22 * np.sin(across * 120 + 2 * np.sin(across * 17)))[..., None] * (0.6 + 0.4 * up)[..., None]
        if inside == "blinds":
            held *= np.where((up * 34) % 1 < 0.62, 0.9, 0.2)[..., None] * np.where(up < 0.28, 0.6, 1.0)[..., None]
        if inside == "tv":
            held *= (0.25 + 1.4 * np.exp(-((across - 0.3) ** 2 / 0.05 + (up - 0.35) ** 2 / 0.06)))[..., None]
        picture = Image.fromarray(np.uint8(np.clip(held, 0, 1) * 255))
        draw = ImageDraw.Draw(picture)
        if inside == "person":
            draw.ellipse([300, 110, 362, 186], (26, 20, 16))
            draw.rounded_rectangle([268, 180, 396, 400], 40, (30, 22, 18))
        if inside == "plants":
            for _ in range(70):
                x, y = rng.integers(20, w - 20), h - rng.integers(0, 150)
                draw.line([(x, h), (x + rng.integers(-60, 60), y)], (14, 30, 10), int(rng.integers(4, 13)))
        picture = picture.filter(ImageFilter.GaussianBlur(2.2))
        street.look(name, (0.02, 0.02, 0.025), roughness=0.07, emissive=save(f"{name.lower()}.jpg", np.asarray(picture, "f4") / 255), glow=glow)


def bay(look: str, window: str, grille: bool, balcony: bool):
    """One bay's pieces: a wall facing +Z with a window set back in it, and what is before the window."""
    parts = {name: Pieces(2.4) for name in (look, "Metal", window, "Concrete")}
    wall, metal, pane, band = parts[look], parts["Metal"], parts[window], parts["Concrete"]
    half, x, y0, y1, deep = BAY / 2, 1.12, 0.95 if not balcony else 0.35, 2.62, -0.24
    for a, b, c, d in ((-half, 0, half, y0), (-half, y1, half, FLOOR), (-half, y0, -x, y1), (x, y0, half, y1)):
        wall.face((a, b, 0), (c, b, 0), (c, d, 0), (a, d, 0))
    wall.face((-x, y0, 0), (-x, y0, deep), (-x, y1, deep), (-x, y1, 0))
    wall.face((x, y0, deep), (x, y0, 0), (x, y1, 0), (x, y1, deep))
    wall.face((-x, y1, deep), (x, y1, deep), (x, y1, 0), (-x, y1, 0))
    wall.face((-x, y0, 0), (x, y0, 0), (x, y0, deep), (-x, y0, deep))
    pane.face((-x, y0, deep), (x, y0, deep), (x, y1, deep), (-x, y1, deep), [(0, 0), (1, 0), (1, 1), (0, 1)])
    for at in (-x + 0.03, -0.38, 0.38, x - 0.03):
        metal.box((at - 0.03, y0, deep), (at + 0.03, y1, deep + 0.05))
    for at in (y0 + 0.03, y1 - 0.55, y1 - 0.03):
        metal.box((-x, at - 0.03, deep), (x, at + 0.03, deep + 0.055))
    band.box((-half, FLOOR - 0.2, 0), (half, FLOOR, 0.10))
    band.box((-half, 0, 0), (-half + 0.18, FLOOR - 0.2, 0.06))
    if grille:
        for at in np.arange(-x + 0.06, x, 0.17):
            metal.box((at - 0.008, y0 - 0.02, 0.10), (at + 0.008, y1 - 0.4, 0.116))
        for at in (y0, y0 + 0.62, y1 - 0.4):
            metal.box((-x, at - 0.012, 0.09), (x, at + 0.012, 0.125))
    if balcony:
        band.box((-half + 0.12, 0.0, 0), (half - 0.12, 0.16, 1.0))
        for at in np.arange(-half + 0.2, half - 0.12, 0.14):
            metal.box((at - 0.01, 0.16, 0.95), (at + 0.01, 1.12, 0.97))
        metal.box((-half + 0.12, 1.10, 0.93), (half - 0.12, 1.2, 0.99))
        for at in (-half + 0.13, half - 0.15):
            metal.box((at, 1.10, 0.0), (at + 0.02, 1.14, 0.97))
    # One picture of the wall is one bay of it, so the rain's dirt runs from the window's sill.
    wall.st = [((x + z) / BAY + 0.5, y / FLOOR) for x, y, z in wall.points]
    return parts


#: Each building along a side from the near end: its bays, floors, how far its front stands back, its look.
LEFT_ROW = ((5, 7, 0.0, "Tiled"), (3, 10, 0.9, "RedPlaster"), (5, 6, 0.0, "Brick"), (4, 12, 0.5, "Facade"), (6, 9, 0.0, "BluePlaster"), (4, 14, 0.8, "Concrete"), (5, 11, 0.0, "Cracked"))
RIGHT_ROW = ((4, 9, 0.4, "Plaster"), (4, 6, 0.0, "Peeling"), (4, 12, 0.7, "DarkBrick"), (5, 8, 0.0, "Cracked"), (5, 13, 0.6, "Facade"), (4, 9, 0.0, "RedPlaster"), (6, 12, 0.5, "Tiled"))


def buildings(street: Street, fronts: int):
    for name, color in (("EdgeCyan", (0.3, 4.2, 6.0)), ("EdgePink", (6.0, 0.5, 2.4)), ("EdgeAmber", (6.0, 2.6, 0.4)), ("EdgeViolet", (2.4, 0.8, 6.0))):
        street.look(name, (0.02, 0.02, 0.02), emissive=color)
    #: What a bay may be: its window's room, and whether bars or a balcony stand before it.
    kinds = [("WindowDark", 0, 0), ("WindowWarm", 1, 0), ("WindowDark", 1, 0), ("WindowPale", 0, 0), ("WindowDark", 0, 1), ("WindowWarm", 0, 1),
             ("WindowCold", 0, 0), ("WindowPlants", 0, 1), ("WindowTv", 0, 0), ("WindowRed", 0, 0), ("WindowPlants", 1, 0), ("WindowTv", 0, 1)]  # fmt: skip
    shares = np.array([0.12, 0.13, 0.09, 0.11, 0.08, 0.10, 0.09, 0.07, 0.07, 0.05, 0.05, 0.04])
    rng = np.random.default_rng(11)
    count, made, last = 0, set(), None

    def place(shape, x, y, z, side):
        nonlocal count
        it = UsdGeom.Xform.Define(street.stage, f"/Street/Built/Bay{count}")
        count += 1
        it.GetPrim().GetReferences().AddReference(f"./props/made/{shape}.usdc")
        it.GetPrim().SetInstanceable(True)
        it.AddTranslateOp().Set(Gf.Vec3d(float(x), float(y), float(z)))
        it.AddRotateYOp().Set(90.0 if side < 0 else -90.0)

    for side, row in ((-1, LEFT_ROW), (1, RIGHT_ROW)):
        z = NEAR
        for bays, floors, back, look in row:
            x = side * (9.0 + back)
            top = SHOP + floors * FLOOR
            facing = 90 if side < 0 else -90
            # Each building keeps to a few kinds of bay, as one is built with.
            own = rng.choice(12, 6, replace=False, p=shares / shares.sum())
            for i in range(bays):
                at = z - (i + 0.5) * BAY
                front = rng.choice([k for k in range(fronts) if k != last])
                last = front
                place(f"shop_{front}", x, 0.0, at, side)
                if rng.random() < 0.55 and not (side < 0 and -7.5 < at < 0.5):
                    at_front(street, f"awning_{rng.integers(3)}", (x - side * 0.02, 3.32, at), facing)
                for floor in range(floors):
                    y = SHOP + floor * FLOOR
                    kind = rng.choice(own, p=shares[own] / shares[own].sum())
                    if (look, kind) not in made:
                        made.add((look, kind))
                        window, grille, balcony = kinds[kind]
                        street.shape(f"bay_{look.lower()}_{kind}", bay(look, window, bool(grille), bool(balcony)))
                    place(f"bay_{look.lower()}_{kind}", x, y, at, side)
                    near = y < 24 and z > -62
                    if kinds[kind][2] and near:
                        if rng.random() < 0.6:
                            at_front(street, f"washing_{rng.integers(4)}", (x, y, at), facing)
                        for _ in range(int(rng.integers(0, 4))):
                            at_front(street, f"plant_{rng.integers(3)}", (x - side * rng.uniform(0.4, 0.8), y + 0.16, at + rng.uniform(-1.4, 1.4)), rng.uniform(0, 360), rng.uniform(1.0, 1.8))
                    elif near and rng.random() < 0.34:
                        street.prop("exterior_aircon_unit", "unit_rusted" if rng.random() < 0.5 else "unit", (x - side * 0.32, y + 0.52, at + rng.uniform(-0.5, 0.5)), facing, 1.1)
                    elif near and rng.random() < 0.14:
                        at_front(street, f"plant_{rng.integers(3)}", (x - side * 0.02, y + 0.93, at + rng.uniform(-0.8, 0.8)), rng.uniform(0, 360), 1.1)
            wall = street.of(look)
            inner, outer = sorted((x + side * 0.26, x + side * 8.0))
            wall.box((inner, SHOP, z - bays * BAY), (outer, top, z))
            low, high = sorted((x, x + side * 0.3))
            wall.box((low, 0.0, z - 0.02), (high, top, z))
            wall.box((low, 0.0, z - bays * BAY), (high, top, z - bays * BAY + 0.02))
            # A line of light up the building's corner, over the shops.
            edge = ("EdgeCyan", "EdgePink", "", "EdgeAmber", "EdgeViolet", "", "EdgeCyan")[(count + floors) % 7]
            if edge:
                low, high = sorted((x - side * 0.10, x - side * 0.02))
                street.of(edge).box((low, SHOP + 0.4, z - 0.36), (high, top - 0.3, z - 0.28))
            low, high = sorted((x - side * 0.12, x + side * 0.4))
            street.of("Concrete").box((low, top, z - bays * BAY), (high, top + 0.9, z))
            z -= bays * BAY
    # The block that closes the street, and dark towers behind both rows.
    street.of("Concrete").box((-17, 0, FAR - 16), (17, 13, FAR - 8))
    # What stands on its roof, before the tower: a parapet, stair heads, water tanks on legs and masts.
    street.of("Concrete").box((-17, 13, FAR - 8.4), (17, 13.7, FAR - 8))
    for x, wide, high in ((-13.5, 3.2, 2.6), (-3.2, 4.4, 3.1), (9.4, 3.4, 2.4)):
        street.of("Concrete").box((x, 13, FAR - 13), (x + wide, 13 + high, FAR - 10))
        street.of("Metal").box((x - 0.15, 13 + high, FAR - 13.1), (x + wide + 0.15, 13.12 + high, FAR - 9.8))
    for x, r in ((-8.2, 1.15), (3.6, 1.0), (5.9, 1.0), (14.4, 1.2)):
        for leg in ((-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7)):
            street.of("Metal").tube([(x + leg[0] * r, 13, FAR - 11 + leg[1] * r), (x + leg[0] * r, 14.7, FAR - 11 + leg[1] * r)], 0.06, 5)
        street.of("Tin").tube([(x, 14.7, FAR - 11), (x, 17.0, FAR - 11)], r, 16)
        street.of("Tin").tube([(x, 17.0, FAR - 11), (x, 17.12, FAR - 11)], r * 0.9, 16)
    for x, high in ((-15.6, 6.5), (1.9, 7.5), (12.6, 5.5)):
        street.of("Metal").tube([(x, 13, FAR - 9.6), (x, 13 + high, FAR - 9.6)], 0.045, 5)
        for up in (0.6, 0.75, 0.9):
            street.of("Metal").tube([(x - 1.1 * up, 13 + high * up, FAR - 9.6), (x + 1.1 * up, 13 + high * up, FAR - 9.6)], 0.028, 4)
    for i, (x, y) in enumerate((x, y) for y in np.arange(1.4, 12, 3.2) for x in np.arange(-15.5, 16, 2.6)):
        street.lit_face("End", ("WindowWarm", "WindowDark", "WindowPale", "WindowDark", "WindowDark")[(i * 7 + i // 9) % 5], (x, y + 0.6, FAR - 7.97), 1.7, 1.5, 180, WHITE, 1, light=False)
    for x, z, wide, high in ((-20, -70, 9, 62), (21, -84, 10, 74), (-17, -112, 11, 58), (15, -118, 9, 66), (-27, -40, 8, 48), (27, -46, 8, 56)):
        street.of("Concrete").box((x - wide / 2, 0, z - 5), (x + wide / 2, high, z + 5))
        for y in np.arange(14, high - 2, 3.4):
            for i in range(4):
                if rng.random() < 0.33:
                    street.lit_face("Far", rng.choice(("WindowWarm", "WindowPale", "WindowCold")), (x + (i - 1.5) * wide / 4.4, y, z + 5.02), 1.3, 1.5, 180, WHITE, 1, light=False)


def screens(street: Street, side, z):
    """A shop front of eight screens, each in its own housing."""
    wall, wide, high, y = LEFT if side < 0 else RIGHT, 5.4, 2.7, 2.05
    street.lit_face("ScreenWall", "ScreenWall", (wall - side * 0.1, y, z), wide, high, 90 * side, (.3, .7, 1), 2.0)
    metal, enamel = street.of("Metal"), street.of("ChromeEdge")
    near, out = wall - side * 0.09, wall - side * 0.2
    for i in range(5):
        at, thick = z + (i - 2) * wide / 4, 0.075 if i % 4 == 0 else 0.028
        metal.box((min(near, out), y - high / 2 - 0.07, at - thick), (max(near, out), y + high / 2 + 0.07, at + thick))
    for i in range(3):
        at, thick = y + (i - 1) * high / 2, 0.07 if i != 1 else 0.028
        metal.box((min(near, out), at - thick, z - wide / 2), (max(near, out), at + thick, z + wide / 2))
    # A lit lip under it, and the bolts of each housing.
    lip = sorted((out, wall - side * 0.3))
    metal.box((lip[0], y - high / 2 - 0.12, z - wide / 2 - 0.07), (lip[1], y - high / 2 - 0.07, z + wide / 2 + 0.07))
    for i in range(5):
        for j in range(3):
            face = sorted((out, out - side * 0.012))
            enamel.box((face[0], y + (j - 1) * high / 2 - 0.018, z + (i - 2) * wide / 4 - 0.018), (face[1], y + (j - 1) * high / 2 + 0.018, z + (i - 2) * wide / 4 + 0.018))


def signs(street: Street):
    faces = {
        "SignHotel": ((300, 1400), (28, 2, 16), [((.1, .03, .9, .80), "ホテル銀河", of_255((1, .35, .62)), True), ((.1, .84, .9, .96), "24H", of_255(CYAN), False)], of_255(PINK), 8),
        "SignDenno": ((300, 1100), (2, 20, 30), [((.1, .04, .9, .96), "電脳市場", of_255((.55, .98, 1)), True)], of_255(CYAN), 7),
        "SignKaraoke": ((300, 1300), (30, 18, 2), [((.1, .04, .9, .96), "カラオケ", of_255((1, .74, .2)), True)], of_255(AMBER), 7),
        "SignPharmacy": ((420, 420), (4, 60, 26), [((.12, .1, .88, .9), "薬", (220, 255, 230), False)], (210, 255, 225), 5),
        "SignNoodles": ((1600, 300), (120, 8, 6), [((.03, .08, .62, .92), "ラーメン横丁", (255, 240, 214), False), ((.65, .22, .97, .80), "NOODLES", of_255((1, .8, .35)), False)], (255, 214, 150), 5),
        "SignParts": ((1500, 260), (6, 10, 34), [((.02, .1, .5, .9), "PARTS+", of_255(WHITE), False), ((.52, .1, .98, .9), "電子部品", of_255(CYAN), False)], of_255(VIOLET), 5),
        "SignHostel": ((900, 260), (200, 204, 210), [((.05, .15, .95, .85), "SLEEP 3F", (22, 26, 40), False)], None, 3),
        "SignBridge": ((2200, 300), (3, 0, 1), [((.01, .06, .99, .94), "24時間営業  NEON WARD", of_255((1, .16, .24)), False)], None, 13),
        "SignBell": ((420, 420), (22, 2, 34), [((.14, .1, .86, .9), "鈴", of_255((.86, .5, 1)), False)], of_255((.7, .3, 1)), 7),
        "SignArrow": ((900, 260), (3, 1, 2), [((.02, .08, .98, .92), "24時間", of_255((1, .22, .2)), False)], None, 12),
        "SignDrive": ((900, 420), (8, 60, 86), [((.05, .1, .95, .55), "HOSHI", (235, 250, 255), False), ((.05, .6, .95, .88), "星の飲みもの", of_255((1, .82, .4)), False)], None, 4),
    }
    for name, (size, back, parts, border, glow) in faces.items():
        street.look(name, (0.03, 0.03, 0.03), roughness=0.18, emissive=sign_picture(name.lower(), size, back, parts, border), glow=glow)
    # Faces a live picture is wired into; these pictures stand in for it.
    ads = [((.08, .015, .92, .10), "NEO TATO", of_255(PINK), False), ((.06, .12, .94, .19), "明日はもう来ている", of_255(CYAN), False), ((.2, .23, .8, .40), "夢", (255, 236, 210), False),
           ((.08, .43, .92, .50), "MIRAI AIR", of_255(AMBER), False), ((.2, .53, .8, .68), "雨", of_255((.6, .85, 1)), False), ((.06, .70, .94, .77), "KITSUNE", of_255((1, .4, .2)), False), ((.2, .80, .8, .97), "光", of_255((1, .5, .9)), False)]
    live = {
        "Tower": ((512, 2560), (6, 10, 44), ads, of_255((.4, .8, 1)), 5),
        "ScreenWall": ((1280, 720), (4, 30, 60), [((.05, .2, .95, .8), "8K 120Hz", of_255(CYAN), False)], None, 4),
        "SignTicker": ((1600, 160), (10, 2, 0), [((.02, .1, .98, .9), "本日開店 OPEN ALL NIGHT 24H", of_255(AMBER), False)], None, 8),
        "SignGirder": ((480, 1280), (20, 0, 40), [((.08, .05, .92, .95), "未来都市", of_255((.8, .4, 1)), True)], of_255(VIOLET), 7),
    }
    for name, (size, back, parts, border, glow) in live.items():
        street.look(name, (0.03, 0.03, 0.03), roughness=0.12, emissive=sign_picture(name.lower(), size, back, parts, border, tubes=0.0), glow=glow)
    running = [((.0, .08, .33, .92), "本日開店", of_255(AMBER), False), ((.34, .08, .66, .92), "OPEN ALL NIGHT", of_255((1, .25, .5)), False), ((.67, .08, .99, .92), "電子部品 24H", of_255(CYAN), False)]
    sign_picture("running_words", (4800, 256), (0, 0, 0), running, None, tubes=0.0)

    street.of("Concrete").box((-6.4, 0, -116), (7.6, 78, -108.2))
    street.lit_face("Tower", "Tower", (0.6, 43.5, -108.0), 12.0, 60.0, 180, (.4, .42, 1), 0.3)
    for x in (-6.2, 7.4):
        street.look("TowerEdge", (0.02, 0.02, 0.02), emissive=(0.5, 2.8, 6.0))
        street.of("TowerEdge").box((x - 0.12, 14, -108.2), (x + 0.12, 76, -107.9))
    street.hanging_sign("SignHotel", 1, 9.0, -11.0, 1.2, 5.0, (1, .16, .36), 2.0)
    street.hanging_sign("SignGirder", -1, 9.4, -7.0, 1.5, 4.0, (.5, .16, 1), 2.0)
    street.hanging_sign("SignDenno", -1, 8.2, -19.5, 1.2, 4.3, (.12, .8, 1), 2.2)
    street.hanging_sign("SignKaraoke", 1, 9.6, -22.5, 1.2, 5.0, (1, .5, .1), 2.0)
    street.hanging_sign("SignPharmacy", -1, 5.1, -14.6, 1.1, 1.1, (.2, 1, .5), 2.4)
    street.hanging_sign("SignHotel", -1, 11.5, -37.0, 1.5, 6.6, (1, .16, .36), 1.8)
    street.hanging_sign("SignDenno", 1, 10.5, -41.0, 1.5, 5.4, (.12, .8, 1), 1.8)
    street.hanging_sign("SignKaraoke", -1, 12.0, -56.0, 1.6, 6.8, (1, .5, .1), 1.6)
    street.hanging_sign("SignHostel", -1, 4.9, -29.0, 2.6, 0.8, (.9, .93, 1), 2.2)
    street.hanging_sign("SignDrive", 1, 5.4, -17.0, 2.6, 1.2, (.3, .75, 1), 2.0)
    street.hanging_sign("SignPharmacy", 1, 5.6, -27.4, 1.3, 1.3, (.2, 1, .5), 2.4)
    street.hanging_sign("SignKaraoke", 1, 8.6, -33.0, 1.1, 4.6, (1, .5, .1), 2.2)
    street.hanging_sign("SignHotel", -1, 7.6, -32.5, 1.1, 4.4, (1, .16, .36), 2.2)
    street.hanging_sign("SignDenno", -1, 8.4, -46.0, 1.3, 4.7, (.12, .8, 1), 2.2)
    street.hanging_sign("SignDrive", 1, 5.4, -48.0, 2.6, 1.2, (.3, .75, 1), 2.0)
    street.hanging_sign("SignBell", 1, 5.2, -55.5, 1.4, 1.4, (.7, .3, 1), 2.4, light=False)
    street.hanging_sign("SignKaraoke", 1, 10.0, -60.0, 1.6, 6.4, (1, .5, .1), 2.0)
    street.hanging_sign("SignDenno", -1, 9.0, -66.0, 1.6, 6.0, (.12, .8, 1), 2.2)
    street.hanging_sign("SignHotel", 1, 10.5, -72.0, 1.8, 7.4, (1, .16, .36), 2.2)
    street.hanging_sign("SignPharmacy", -1, 5.4, -61.0, 1.4, 1.4, (.2, 1, .5), 2.4, light=False)
    street.wall_sign("SignNoodles", 1, 4.0, -66.0, 6.0, 0.95, (1, .22, .1), 2.4, light=False)
    street.wall_sign("SignParts", -1, 3.95, -72.0, 5.6, 0.85, (.35, .5, 1), 2.4, light=False)
    # What the block at the street's end wears, that all of the road is seen against.
    end = FAR - 7.9
    street.lit_face("SignDrive", "SignDrive", (-0.2, 9.6, end), 7.0, 3.2, 180, (.3, .75, 1), 2.4)
    street.lit_face("SignNoodles", "SignNoodles", (0.0, 4.2, end), 9.6, 1.7, 180, (1, .22, .1), 2.6)
    street.lit_face("SignHotel", "SignHotel", (7.2, 7.6, end), 1.9, 8.4, 180, (1, .16, .36), 2.2, light=False)
    street.lit_face("SignKaraoke", "SignKaraoke", (-7.2, 7.6, end), 1.9, 8.2, 180, (1, .5, .1), 2.0, light=False)
    screens(street, 1, -38.5)
    street.wall_sign("SignNoodles", -1, 4.0, -40.0, 6.0, 0.95, (1, .22, .1), 2.4)
    street.wall_sign("SignNoodles", -1, 4.0, 1.2, 6.0, 0.95, (1, .22, .1), 2.4)
    street.wall_sign("SignParts", 1, 3.95, 5.5, 5.6, 0.85, (.35, .5, 1), 2.2)
    street.wall_sign("SignTicker", 1, 3.95, -14.6, 6.4, 0.64, (1, .5, .08), 2.2)
    screens(street, -1, -3.4)

    # Lamps held out from the walls that wash the bricks and concrete above the shops in color.
    for side, y, z, long, color, radiance in (
        (-1, 4.75, -4.6, 4.2, (.08, .62, 1), 26), (1, 4.75, -9.4, 3.6, (1, .1, .45), 26), (-1, 5.6, -16.2, 4.0, (1, .14, .5), 28),
        (1, 6.2, -19.8, 4.0, (.1, .75, 1), 28), (-1, 5.6, -25.5, 4.4, (.36, .16, 1), 34), (1, 6.2, -30.0, 4.4, (1, .32, .06), 28),
        (-1, 5.6, -37.0, 4.4, (.08, .62, 1), 28), (1, 5.6, -43.0, 4.4, (1, .12, .5), 28)):
        street.wall_washer(side, y, z, long, color, 14 * radiance)

    # And one, low, that lifts the block at the street's end out of the dark.
    street.rect_light("EndWash", (0.0, 0.6, FAR - 1.5), 22.0, 0.5, 0, (.45, .3, 1), 6.0)

    # The arrow that points into the side street, its tubes three deep, over the right pavement.
    def arrow(grown):
        points = [(-2.5 - grown * 1.35, 0), (-1.45, 1.05 + grown * 1.2), (-1.45, .55 + grown), (2.6 + grown, .55 + grown), (2.6 + grown, -.55 - grown), (-1.45, -.55 - grown), (-1.45, -1.05 - grown * 1.2), (-2.5 - grown * 1.35, 0)]
        return rounded([(7.15 + a, 5.15 + b, -5.4) for a, b in points], .06)

    street.neon("NeonArrow", (.06, .85, 1), 17, [arrow(g) for g in (0.0, 0.17, 0.34)], 0.028)
    street.lit_face("SignArrow", "SignArrow", (7.3, 5.15, -5.45), 3.3, 0.95, 180, (1, .12, .12), 2.2)
    street.rect_light("ArrowGlow", (7.0, 5.15, -5.36), 5.2, 1.9, 180, (.08, .82, 1), 1.0)
    street.of("Metal").box((4.9, 5.02, -5.75), (9.6, 5.10, -5.62))
    street.of("Metal").box((5.4, 4.2, -5.62), (9.6, 6.1, -5.56))
    # Words of bent glass over the shops.
    left = lambda z, y: (lambda a, b: (LEFT + 0.16, y + b, z - a))
    right = lambda z, y: (lambda a, b: (RIGHT - 0.18, y + b, z + a))
    street.neon("NeonOpen", (1, .09, .16), 22, lettering("OPEN", right(-1.6, 2.2), 0.62), 0.02)
    street.neon("NeonBar", (1, .12, .55), 22, lettering("BAR", left(-10.1, 4.6), 1.0), 0.026)
    street.neon("NeonHero", (.1, .8, 1), 20, lettering("HERO", left(-24.6, 4.7), 1.1), 0.028)


def footbridge(street: Street):
    """The bridge over the street, with its red sign, and a lattice of small signs beside it."""
    z, metal = -27.0, street.of("Metal")
    street.of("Concrete").box((-9.5, 5.7, z - 1.4), (9.5, 6.1, z + 1.4))
    street.look("BridgePaint", (0.2, 0.02, 0.016), roughness=0.4)
    paint = street.of("BridgePaint")
    paint.box((-9.5, 5.45, z + 1.36), (9.5, 6.15, z + 1.5))
    for front in (z + 1.42, z - 1.42):
        for x in np.arange(-9.2, 9.3, 1.32):
            metal.box((x - 0.035, 6.1, front - 0.035), (x + 0.035, 8.6, front + 0.035))
            if x < 8.5:
                metal.tube([(x, 6.15, front), (x + 0.66, 7.3, front), (x + 1.32, 8.55, front)], 0.02, 6)
        for y in (7.2, 8.6):
            metal.box((-9.5, y - 0.05, front - 0.05), (9.5, y + 0.05, front + 0.05))
    metal.box((-5.6, 6.55, z + 1.5), (5.6, 8.05, z + 1.62))
    street.lit_face("SignBridge", "SignBridge", (0, 7.3, z + 1.64), 10.8, 1.42, 180, (1, .1, .14), 3.6)
    x, z = 7.3, -14.4
    for dx in (-0.5, 0.5):
        for dz in (-0.35, 0.35):
            metal.box((x + dx - 0.05, 0, z + dz - 0.05), (x + dx + 0.05, 8.6, z + dz + 0.05))
    for i in range(8):
        y = 1.0 + i
        for dz in (-0.35, 0.35):
            metal.tube([(x - 0.5, y, z + dz), (x, y + 0.5, z + dz), (x + 0.5, y + 1, z + dz)], 0.018, 6)
        metal.box((x - 0.55, y, z - 0.4), (x + 0.55, y + 0.05, z + 0.4))
    for y in (7.7, 6.1):
        street.lit_face("SignBell", "SignBell", (x, y, z + 0.44), 1.0, 1.0, 180, (.62, .2, 1), 2.6, light=y > 7)


def street_lamp(street: Street, side, z, cold=True, shines=True):
    x, metal = side * (CURB + 0.75), street.of("Metal")
    metal.tube([(x, 0, z), (x, 0.9, z)], 0.13, 12)
    metal.tube([(x, 0.9, z), (x, 5.6, z), (x, 6.7, z), (x - side * 0.5, 7.35, z), (x - side * 1.7, 7.55, z)], 0.062, 12)
    metal.box((x - side * 1.95 - 0.28, 7.5, z - 0.13), (x - side * 1.95 + 0.28, 7.62, z + 0.13))
    street.look("LampCold", (0.5, 0.5, 0.5), emissive=(16, 26, 25))
    street.look("LampWarm", (0.5, 0.5, 0.5), emissive=(26, 17, 8))
    street.of("LampCold" if cold else "LampWarm").box((x - side * 1.95 - 0.22, 7.485, z - 0.09), (x - side * 1.95 + 0.22, 7.5, z + 0.09))
    if shines:
        it = UsdLux.SphereLight.Define(street.stage, f"/Street/Lights/{street.number('Lamp')}")
        it.CreateRadiusAttr(0.09)
        it.CreateNormalizeAttr(False)
        it.CreateIntensityAttr(4200.0)
        it.CreateColorAttr(Gf.Vec3f(*((.62, 1.0, .95) if cold else (1.0, .66, .34))))
        shaping = UsdLux.ShapingAPI.Apply(it.GetPrim())
        shaping.CreateShapingConeAngleAttr(58.0)
        shaping.CreateShapingConeSoftnessAttr(0.6)
        it.AddTranslateOp().Set(Gf.Vec3d(x - side * 1.95, 7.38, z))
        it.AddRotateXYZOp().Set(Gf.Vec3f(-90, 0, 0))


def shop_light(street: Street):
    """What the lit shops throw over the pavement and the road, one light for each few of them, whose windows
    themselves are what the wet road mirrors."""
    warm, cold, pink = (1.0, 0.74, 0.46), (0.66, 0.88, 1.0), (1.0, 0.36, 0.66)
    for side, z, color in ((-1, 5, warm), (-1, -11.5, pink), (-1, -22, warm), (-1, -47, cold), (1, -1.5, cold), (1, -12, warm), (1, -24, cold), (1, -49, warm), (-1, -63, pink), (1, -65, cold), (-1, -78, warm), (1, -80, warm)):
        street.rect_light("ShopLight", (side * 8.55, 1.5, z), 8.5, 2.1, 90 * side, color, 5.2, mirrored=False)


def lanterns(street: Street):
    paper = np.zeros((512, 1024, 3), "f4")
    up = np.linspace(1, 0, 512)[:, None]
    lit = (0.35 + 0.65 * np.exp(-((up - 0.42) / 0.3) ** 2)) * (0.72 + 0.28 * np.abs(np.sin(up * math.pi * 11)) ** 0.6)
    paper[:] = lit[..., None] * np.array([1.0, 0.24, 0.09], "f4")
    ink = Image.fromarray(np.uint8(paper * 255))
    for at in (128, 640):
        words(ImageDraw.Draw(ink), (at, 90, at + 256, 440), "麺", (40, 4, 2), JAPANESE)
    paper = np.asarray(ink, "f4") / 255
    paper[:28] = paper[-28:] = 0.004
    street.look("Lantern", (0.3, 0.05, 0.03), roughness=0.8, emissive=save("lantern.jpg", paper), glow=3.6)
    ways = np.linspace(0, math.pi, 13)
    body = Pieces()
    body.loft([((0, -0.27 * math.cos(w), 0), 0.03 + 0.24 * math.sin(w) ** 0.8, 0.03 + 0.24 * math.sin(w) ** 0.8) for w in ways], 24)
    body.st = [((i % 24) / 24 + 0.25, i // 24 / 12) for i in range(len(body.st))]
    street.shape("lantern", {"Lantern": body, "Cable": Pieces().tube([(0, 0.27, 0), (0, 0.6, 0)], 0.008)})
    for i in range(7):
        for side, x, y, z in ((1, 7.7, 3.1, 2.2 - i * 0.95), (-1, -7.9, 3.15, -11.2 - i * 1.05)):
            swing = 2.6 * math.sin(i * 1.7)
            codes = range(0, LAST + 1, 30)
            street.moving(f"Lantern{'Right' if side > 0 else 'Left'}{i}", "lantern", at=(x, y, z), turn=(swing, 0, 0), turns={c: (swing + 3 * math.sin(2 * math.pi * c / 150 + i), 0, 4 * math.sin(2 * math.pi * c / 214 + i)) for c in codes})
    for x, a, b in ((7.7, 2.7, -4.0), (-7.9, -10.7, -18.0)):
        street.of("Cable").tube([(x, 3.72 - 0.03 * math.sin(math.pi * t), a + (b - a) * t) for t in np.linspace(0, 1, 12)], 0.012)
        for z in (a, b):
            street.of("Metal").tube([(x, 0.1, z), (x, 3.75, z)], 0.035, 8)
    # Each row shines as one long panel to the street and one to the wall behind it, which rays find the shadows of.
    for side, x, z in ((1, 7.7, -0.65), (-1, -7.9, -14.35)):
        for ahead, facing, mirrored in ((-0.33, 90, True), (0.33, -90, False)):
            street.rect_light("Lanterns", (x + side * ahead, 2.98, z), 6.2, 0.42, facing * side, (1.0, 0.22, 0.08), 2.2, mirrored)


def left_about(street: Street):
    """What stands and hangs along the pavements."""
    rng = np.random.default_rng(8)
    metal = street.of("Metal")
    for side in (-1, 1):
        x = side * (CURB + 0.3)
        # Open where people cross the road.
        for a, b in ((14.0, 5.6), (-12.6, -25.0), (-30, -32.4), (-35.9, -48)):
            count = max(2, round((a - b) / 1.5))
            for z in np.linspace(a, b, count):
                metal.tube([(x, CURB_HEIGHT, z), (x, 1.05, z)], 0.028, 8)
            for y in (1.05, 0.62):
                metal.tube([(x, y, a), (x, y, (a + b) / 2), (x, y, b)], 0.024, 8)
    for side, z in ((-1, 2.8), (1, -8.2), (-1, -21.5), (1, -30)):
        wall = side * 9.0
        for i in range(8):
            street.prop("modular_pipes", "pipe", (wall - side * 0.16, 4.4 + 2 * i, z), 0)
    for side, x, z, turn in ((1, 8.6, -7.4, -90), (-1, -8.6, -8.7, 90), (1, 8.6, -24, -90)):
        street.prop("utility_box_01", "cabinet", (x, CURB_HEIGHT, z), turn, 1.1)
    for i, (x, z, turn, size) in enumerate(((-6.5, 3.9, 20, 1.0), (-6.55, 3.2, 150, 1.0), (-6.45, 2.6, 260, 0.9), (8.2, -8.6, 80, 1.2), (8.3, -9.3, 10, 1.0), (-8.3, -20, 40, 1.1))):
        street.prop("trashbag", "bag", (x, CURB_HEIGHT, z), turn, size)
    street.prop("metal_trash_can", "can", (-8.45, CURB_HEIGHT, 4.6), 40)
    street.prop("metal_trash_can", "can_rusted", (-8.4, CURB_HEIGHT, 3.85), 110)
    for i, (x, y, z, turn) in enumerate(((8.4, 0, 0.9, 4), (8.42, 0.26, 0.9, 12), (8.4, 0.52, 0.92, -5), (8.25, 0, 0.35, 78), (-8.4, 0, -9.7, 8), (-8.4, 0.26, -9.7, -6))):
        street.prop("plastic_crate_01", "crate", (x, CURB_HEIGHT + y, z), turn)
    street.prop("cardboard_box_01", "carton", (8.3, CURB_HEIGHT + 0.18, 1.6), 30)
    street.prop("cardboard_box_01", "carton", (8.32, CURB_HEIGHT + 0.53, 1.6), 65, 0.9)
    for i in range(4):
        street.prop("metal_stool_01", "stool", (-8.0, CURB_HEIGHT, 2.4 - i * 0.8), i * 31)
    cable = street.of("Cable")
    for i in range(16):
        a = np.array([LEFT, rng.uniform(9, 20), rng.uniform(-60, 2)])
        b = np.array([RIGHT, a[1] + rng.uniform(-3, 3), a[2] + rng.uniform(-6, 6)])
        sag = rng.uniform(0.5, 1.6)
        cable.tube([a + (b - a) * t - np.array([0, 4 * sag * t * (1 - t), 0]) for t in np.linspace(0, 1, 18)], rng.choice([0.014, 0.02, 0.03]))
    for side in (-1, 1):
        for i in range(4):
            cable.tube([(side * 8.75, 5.0 + i * 0.07 - 0.35 * abs(math.sin(z * 0.45 + i * 0.4)), z) for z in np.linspace(NEAR, FAR, 90)], 0.016)


def roadworks(street: Street):
    """A hole in the road that a steel sheet covers, with cones and a barrier about it: USD's own shapes, each
    given by its sizes alone."""
    stage, under = street.stage, "/Street/Props/Roadworks"
    # Once around a rail and eight times along it.
    across, along = np.meshgrid(np.arange(128), np.arange(1024))
    stripes = (((across + along) // 64) % 2)[..., None]
    paper = stripes * np.array([0.9, 0.9, 0.86]) + (1 - stripes) * np.array([0.8, 0.05, 0.03])
    street.look("RoadworksStripes", save("roadworks_stripes.jpg", paper), roughness=0.35)
    street.look("RoadworksCone", (0.85, 0.13, 0.02), roughness=0.42)
    street.look("RoadworksRubber", (0.02, 0.02, 0.021), roughness=0.7)
    street.look("RoadworksSteel", (0.3, 0.3, 0.31), roughness=0.34, metallic=1.0)
    street.look("RoadworksLamp", (0.5, 0.25, 0.02), roughness=0.3, emissive=(9.0, 3.6, 0.25))
    UsdGeom.Xform.Define(stage, under)

    def shape(kind, name, look, at, sizes, turn=0.0, scale=None):
        it = kind.Define(stage, f"{under}/{street.number(name)}")
        for size, value in sizes.items():
            it.GetPrim().GetAttribute(size).Set(value)
        it.AddTranslateOp().Set(Gf.Vec3d(*map(float, at)))
        it.AddRotateYOp().Set(float(turn))
        if scale:
            it.AddScaleOp().Set(Gf.Vec3f(*scale))
        UsdShade.MaterialBindingAPI.Apply(it.GetPrim()).Bind(UsdShade.Material.Get(stage, f"/Street/Looks/{look}"))

    shape(UsdGeom.Plane, "Sheet", "RoadworksSteel", (-4.9, 0.02, -6.3), {"axis": "Y", "width": 1.5, "length": 2.2}, 4)
    for x, z, turn in ((-3.8, -4.7, 12), (-3.85, -5.9, -20), (-3.85, -7.2, 35), (-4.7, -7.8, 5)):
        shape(UsdGeom.Cube, "Foot", "RoadworksRubber", (x, 0.02, z), {"size": 1.0}, turn, (0.38, 0.04, 0.38))
        shape(UsdGeom.Cone, "Cone", "RoadworksCone", (x, 0.38, z), {"axis": "Y", "radius": 0.15, "height": 0.68}, turn)
    # The barrier, square to whoever comes down the street.
    for x in (-5.55, -4.35):
        shape(UsdGeom.Cylinder, "Post", "RoadworksSteel", (x, 0.55, -4.95), {"axis": "Y", "radius": 0.025, "height": 1.1})
        shape(UsdGeom.Cylinder, "PostFoot", "RoadworksRubber", (x, 0.04, -4.95), {"axis": "Y", "radius": 0.2, "height": 0.08})
        shape(UsdGeom.Sphere, "Lamp", "RoadworksLamp", (x, 1.18, -4.95), {"radius": 0.085})
    for y in (0.95, 0.55):
        shape(UsdGeom.Capsule, "Rail", "RoadworksStripes", (-4.95, y, -4.88), {"axis": "X", "radius": 0.05, "height": 1.3})


def movement(street: Street):
    """All that moves; gives who walks, what they hold and the seconds their feet land at."""
    people_shapes(street)
    vehicle_shapes(street)
    rides(street)
    # Its headlight ahead of it and its tail light behind.
    it = UsdLux.SphereLight.Define(street.stage, "/Street/Moving/Rider/Body/Headlight")
    it.CreateRadiusAttr(0.05)
    it.CreateNormalizeAttr(False)
    it.CreateIntensityAttr(2600.0)
    it.CreateColorAttr(Gf.Vec3f(.85, .93, 1))
    shaping = UsdLux.ShapingAPI.Apply(it.GetPrim())
    shaping.CreateShapingConeAngleAttr(24.0)
    shaping.CreateShapingConeSoftnessAttr(0.7)
    it.AddTranslateOp().Set(Gf.Vec3d(0, 0.74, -1.0))
    it.AddRotateXYZOp().Set(Gf.Vec3f(-9, 0, 0))
    it = UsdLux.SphereLight.Define(street.stage, "/Street/Moving/Rider/Body/Taillight")
    it.CreateRadiusAttr(0.05)
    it.CreateNormalizeAttr(False)
    it.CreateIntensityAttr(110.0)
    it.CreateColorAttr(Gf.Vec3f(1, .05, .03))
    # Its brake light on the road: under the street, where it lights nothing, while the brakes are off.
    lit = it.AddTranslateOp()
    places = switched(ride.paces_ridden(), (0, -40.0, 0.88), (0, 0.90, 0.88))
    lit.Set(Gf.Vec3d(*places[0]))
    for code, at in places.items():
        lit.Set(Gf.Vec3d(*at), code)
    for name in DRIVES:
        drive(street, name)
    # Parked at the curb.
    for i, (shape, side, z, heading) in enumerate((("sedan", -1, -19.5, 0.0), ("sportscar", 1, -27.0, 180.0), ("taxi", -1, -38.4, 0.0), ("sedan", 1, -45.0, 180.0))):
        street.moving(f"Parked{i}", at=(side * (CURB - 1.15), 0.0, z), turn=(0, heading, 0))
        street.moving(f"Parked{i}/Shape", shape)
        wheels(street, f"Parked{i}", shape)
    flight(street, "Flyer", (-1.0, 9.2, -5.5), 3.8, 0.0, 9.0, dives=3.8)
    flight(street, "FlyerComing", (2.4, 12.5, -88.0), 4.4, 180.0, 4.0)
    # The lamp under the first one, which sweeps the road.
    it = UsdLux.SphereLight.Define(street.stage, "/Street/Moving/Flyer/Searchlight")
    it.CreateRadiusAttr(0.09)
    it.CreateNormalizeAttr(False)
    it.CreateIntensityAttr(52000.0)
    it.CreateColorAttr(Gf.Vec3f(.72, .88, 1))
    shaping = UsdLux.ShapingAPI.Apply(it.GetPrim())
    shaping.CreateShapingConeAngleAttr(13.0)
    shaping.CreateShapingConeSoftnessAttr(1.0)
    it.AddTranslateOp().Set(Gf.Vec3d(0, 0.0, -2.2))
    swept = it.AddRotateXYZOp()
    for code in range(0, LAST + 1, 10):
        t = code / 60
        swept.Set(Gf.Vec3f(-62 + 9 * math.sin(0.8 * t), 15 * math.sin(0.55 * t), 0), code)
    blown_papers(street)
    # Who crosses ahead of the motorbike as it slows, who crosses further on, and who goes along the pavements, one in a hurry.
    walkers = [
        ("hooded", "umbrellaclear", "Neutral", [(-6.3, -8.5), (5.8, -8.9), (7.2, -10.4), (7.2, -45)], 1.0, 0.1), ("runner", None, "Proud", [(-7.4, -9.2), (6.4, -9.5), (7.6, -8), (7.6, 30)], 0.98, 0.55),
        ("plain_sand", "umbrellateal", "HandsInPockets", [(5.4, -10.6), (-6.0, -10.3), (-7.3, -12), (-7.3, -50)], 1.03, 0.3), ("suited", "umbrellared", "Strutting", [(3.7, -11.8), (-6.0, -11.6), (-7.0, -10), (-7.0, 25)], 0.98, 0.8),
        ("plain_red", "umbrellablack", "Heavyset", [(-7.3, 0.4), (-7.0, -40)], 1.0, 0.0), ("hooded_teal", "umbrellared", "Proud", [(7.0, 1.0), (7.3, -40)], 0.98, 0.4),
        ("masked_sand", None, "Proud", [(-7.6, -21.0), (-7.2, 30)], 1.02, 0.2, 1.49), ("suited_pink", "umbrellablack", "Strutting", [(7.4, -20.0), (7.2, 10)], 1.0, 0.7),
        ("hooded_red", "umbrellaclear", "HandsInPockets", [(-6.8, -18.0), (-7.4, -60)], 0.97, 0.9), ("runner_yellow", None, "SwingShoulders", [(6.9, -13.5), (7.4, -50)], 1.0, 0.5),
        ("hooded", "umbrellablack", "Depressed", [(-7.7, -31.0), (-7.2, 10)], 1.0, 0.15), ("masked", None, "OnPhoneRight", [(7.5, -33.0), (6.9, 10)], 1.04, 0.35),
        ("hooded_teal", "umbrellaclear", "Neutral", [(6.8, -40.0), (7.2, 10)], 0.99, 0.25), ("runner", None, "Neutral", [(-6.9, -42.0), (-7.2, 10)], 1.0, 0.65),
        ("suited_pink", "umbrellaclear", "Proud", [(-7.4, -43.0), (-7.4, -34.6), (-6.0, -33.3), (6.4, -33.4), (7.4, -31.5), (7.4, 10)], 1.02, 0.05),
        ("plain_red", None, "OnPhoneRight", [(7.6, -28.6), (7.3, -33.0), (6.0, -34.6), (-6.0, -34.8), (-7.5, -36.5), (-7.5, -80)], 1.03, 0.3),
        ("hooded_red", "umbrellared", "Heavyset", [(-6.9, -52.0), (-7.4, 10)], 0.98, 0.6), ("masked_sand", None, "HandsInPockets", [(7.3, -50.0), (7.3, 10)], 1.0, 0.45),
        ("suited", "umbrellateal", "Neutral", [(-7.2, -60.0), (-7.2, 10)], 1.0, 0.75), ("plain_sand", "umbrellared", "LookUp", [(7.0, -58.0), (7.0, 10)], 0.96, 0.5),
        ("hooded", "umbrellaclear", "Proud", [(6.4, -56.0), (-6.2, -56.4), (-7.0, -58), (-7.0, -100)], 1.01, 0.1),
    ]  # fmt: skip
    return {f"Walker{i}": person(street, f"Walker{i}", who, umbrella, walk, points, height, first, *haste) for i, (who, umbrella, walk, points, height, first, *haste) in enumerate(walkers)}


def build(downloads: Path):
    street = Street(downloads)
    stage = street.stage
    P = lambda *a, **k: Prop(downloads, *a, **k)
    P("exterior_aircon_unit", {"unit": ["exterior_aircon_unit"], "unit_rusted": ["exterior_aircon_unit_rusted"]}, share=0.3)
    P("utility_box_01", {"cabinet": ["utility_box_01_box"]}, share=0.35)
    P("trashbag", {"bag": ["trashbag"]}, share=0.45)
    P("metal_trash_can", {"can": ["metal_trash_can", "metal_trash_can_handle_left", "metal_trash_can_handle_right", "metal_trash_can_lid"],
                          "can_rusted": ["metal_trash_can_rust", "metal_trash_can_rust_handle_left", "metal_trash_can_rust_handle_right", "metal_trash_can_rust_lid"]})
    P("plastic_crate_01", {"crate": ["plastic_crate_01"]}, share=0.35)
    P("cardboard_box_01", {"carton": ["cardboard_box_01"]}, share=0.12)
    P("metal_stool_01", {"stool": ["metal_stool_01"]}, share=0.25)
    P("water_manhole_cover", {"manhole": ["water_manhole_cover", "water_manhole_cover_frame"]}, share=0.3)
    P("modular_pipes", {"pipe": ["pipe_200cm_metal"]})
    for i, (name, (source, meters, color)) in enumerate(WALLS.items()):
        weathered_wall(street, name, source, meters, color, 200 + 7 * i)
    street.downloaded_look("Tiles", "long_white_tiles", 1.5, tint=0.5)
    street.downloaded_look("Iron", "corrugated_iron_02", 1.6, tint=0.5)
    street.look("Metal", (0.035, 0.037, 0.042), roughness=0.38, metallic=0.85)
    street.look("Cable", (0.012, 0.012, 0.013), roughness=0.45)
    ground(street)
    window_pictures(street)
    packages(street)
    papers(street)
    shutters(street)
    fronts = shops(street)
    soft_shapes(street)
    bicycle(street)
    stands(street)
    buildings(street, fronts)
    life(street)
    signs(street)
    footbridge(street)
    for side, z, cold, shines in ((-1, -1.5, True, True), (1, -11.8, False, True), (-1, -23.5, True, True), (1, -35, True, False), (-1, -46, False, False), (1, -58, True, False)):
        street_lamp(street, side, z, cold, shines)
    lanterns(street)
    shop_light(street)
    left_about(street)
    roadworks(street)
    sound(street, downloads / "sounds", movement(street), HOLLOWS)

    sky = UsdLux.DomeLight.Define(stage, "/Street/Lights/Sky")
    sky.CreateIntensityAttr(1.0)
    color = night_sky(HERE / "textures" / "NightSky.png")
    sky.CreateColorAttr(Gf.Vec3f(*color))
    sky.CreateTextureFileAttr("./textures/NightSky.png")
    sky.CreateTextureFormatAttr(UsdLux.Tokens.latlong)
    # The sky's own color behind the far towers, which the haze lies before as it does before everything else.
    street.look("NightSky", (0.0, 0.0, 0.0), emissive=(0.035, 0.06, 0.1), roughness=1.0)
    mesh(stage, "/Street/Ground/Sky", [(-260, -4, -215), (260, -4, -215), (260, 240, -215), (-260, 240, -215)], [[0, 1, 2, 3]], [(0, 0), (1, 0), (1, 1), (0, 1)], "/Street/Looks/NightSky")
    camera = UsdGeom.Camera.Define(stage, "/Street/Shot")
    # A large-format camera's: a 40 mm lens before a 54 mm wide sensor, in USD's tenths of the stage's meter.
    camera.CreateFocalLengthAttr(0.40)
    camera.CreateHorizontalApertureAttr(0.54)
    camera.CreateVerticalApertureAttr(0.30375)
    camera.CreateClippingRangeAttr(Gf.Vec2f(0.05, 260))
    camera.CreateFStopAttr(2.4)
    camera.CreateFocusDistanceAttr(3.5)
    # It stands still, and goes after the motorbike, carried by hand, while its time samples play.
    # Rolled first, then tilted, then turned.
    place, turn, focus = camera.AddTranslateOp(), camera.AddRotateZXYOp(), camera.GetFocusDistanceAttr()
    at, turned, focused = ride.shot(0.0)
    place.Set(Gf.Vec3d(*at))
    turn.Set(Gf.Vec3f(*turned))
    focus.Set(focused)
    stage.SetStartTimeCode(0)
    stage.SetEndTimeCode(LAST)
    stage.SetTimeCodesPerSecond(60)
    for code in range(0, LAST + 1, 2):
        at, turned, focused = ride.shot(code / 60)
        place.Set(Gf.Vec3d(*at), code)
        turn.Set(Gf.Vec3f(*turned), code)
        focus.Set(focused, code)
    # A camera on the footbridge that watches the street before it, as a city's do.
    watch = UsdGeom.Camera.Define(stage, "/Street/Watch")
    watch.CreateFocalLengthAttr(0.24)
    watch.CreateHorizontalApertureAttr(0.36)
    watch.CreateVerticalApertureAttr(0.2025)
    watch.CreateClippingRangeAttr(Gf.Vec2f(0.05, 260))
    watch.AddTranslateOp().Set(Gf.Vec3d(2.6, 5.2, -25.3))
    watch.AddRotateXYZOp().Set(Gf.Vec3f(-17, 189, 0))
    street.write()
    dress_the_street()


def night_sky(path: Path) -> "tuple[float, float, float]":
    """Draws the city's night sky, its glow along the horizon and dark overhead, for the dome to light the
    street's gaps and doorways by where they see it, and hands back the color that has open ground lit
    (0.035, 0.06, 0.1)."""
    across, down = 128, 64
    up = np.sin((0.5 - (np.arange(down) + 0.5) / down) * np.pi)[:, None]
    around = (0.5 - (np.arange(across) + 0.5) / across)[None] * 2 * np.pi
    glow = np.exp(-np.clip(up, 0, 1) / 0.22) * (1 + 0.35 * np.cos(around - 0.6))
    above = np.array((0.03, 0.055, 0.1)) + glow[..., None] * np.array((0.075, 0.06, 0.07))
    light = np.where(up[..., None] > 0, above, np.array((0.03, 0.035, 0.045)))
    weight = np.clip(up, 0, 1) * np.sqrt(1 - up**2)
    over = (light * weight[..., None]).sum((0, 1)) / (weight.sum() * across)
    brightest = light.max()
    shown = light / brightest
    shown = np.where(shown <= 0.0031308, shown * 12.92, 1.055 * shown ** (1 / 2.4) - 0.055)
    Image.fromarray(np.uint8(np.round(shown * 255))).save(path, optimize=True)
    return tuple(round(float(each), 4) for each in np.array((0.035, 0.06, 0.1)) / over * brightest)


if __name__ == "__main__":
    build(Path(sys.argv[1]))
