# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What makes the street lived in: weathered walls, shops with something in them, washing, plants, posters,
graffiti, bicycles and litter. The soft and crushed shapes are Blender's, out of `shapes.npz`."""

from __future__ import annotations

import math

import numpy as np
from PIL import Image, ImageDraw, ImageFilter
from street_parts import (
    CURB,
    CURB_HEIGHT,
    HERE,
    JAPANESE,
    LATIN,
    Pieces,
    Street,
    font,
    mesh,
    noise,
    save,
    smooth,
    tiled,
    words,
)

BAY, FLOOR, SHOP = 3.375, 3.2, 4.3
SHAPES = np.load(HERE / "shapes.npz")
GOODS = 8


def turned_by(turn):
    x, y, z = np.radians(turn)
    a = np.array([[1, 0, 0], [0, math.cos(x), -math.sin(x)], [0, math.sin(x), math.cos(x)]])
    b = np.array([[math.cos(y), 0, math.sin(y)], [0, 1, 0], [-math.sin(y), 0, math.cos(y)]])
    c = np.array([[math.cos(z), -math.sin(z), 0], [math.sin(z), math.cos(z), 0], [0, 0, 1]])
    return c @ b @ a


class Soft:
    """Shapes of Blender's put together under one look."""

    def __init__(self, *placed):
        """`placed`: each a shape's name, where it stands, its turn, its size and its place on its look's picture."""
        points, normals, st, faces, count = [], [], [], [], 0
        for name, at, turn, size, part in placed:
            corners = SHAPES[f"{name}/corners"].astype("f8")
            by = turned_by(turn)
            size = np.broadcast_to(np.asarray(size, "f8"), (3,))
            points.append((corners[:, :3] * size) @ by.T + at)
            normals.append((corners[:, 3:6] / size) @ by.T)
            st.append(corners[:, 6:8] * (part[2] - part[0], part[3] - part[1]) + part[:2])
            faces.append(SHAPES[f"{name}/triangles"] + count)
            count += len(corners)
        self.points, self.st, self.faces = np.concatenate(points), np.concatenate(st), np.concatenate(faces)
        normals = np.concatenate(normals)
        self.normals = normals / np.maximum(np.linalg.norm(normals, axis=1, keepdims=True), 1e-9)

    def write(self, stage, path, look):
        mesh(stage, path, self.points, self.faces, self.st, look, self.normals)


WHOLE = (0.0, 0.0, 1.0, 1.0)


def soft(name, at=(0, 0, 0), turn=(0, 0, 0), size=1.0, part=WHOLE):
    return name, np.asarray(at, "f8"), turn, size, part


# --------------------------------------------------------------------------- pictures


def weathered_wall(street: Street, name, source, meters, color, seed, sill=0.95, dirt=1.0):
    """A bay's wall: `source` painted `color`, with the dirt rain washes down from its window's sill."""
    h, w = 728, 768
    per = w / BAY
    wall = tiled(street.downloads / "t" / f"{source}_Diffuse.jpg", (h, w), meters * per)
    rough = tiled(street.downloads / "t" / f"{source}_Rough.jpg", (h, w), meters * per, True)
    normal = tiled(street.downloads / "t" / f"{source}_nor_gl.jpg", (h, w), meters * per)
    y = (1 - (np.arange(h)[:, None] + 0.5) / h) * FLOOR
    x = ((np.arange(w)[None, :] + 0.5) / w - 0.5) * BAY
    rng = np.random.default_rng(seed)
    # Rain runs in narrow lines, longer at the ends of the sill.
    lines = np.interp(np.arange(w), np.arange(0, w + 8, 8), rng.random(w // 8 + 1))[None, :] * 0.6 + rng.random((1, w)) * 0.4
    ends = np.exp(-(((np.abs(x) - 1.1) / 0.1) ** 2))
    reach = 0.25 + 1.1 * lines**2 + 0.7 * ends
    below = np.clip((sill - y) / reach, 0, None)
    streaks = np.where((y < sill) & (np.abs(x) < 1.28), np.exp(-below * 1.6) * smooth(0.35, 0.75, lines + ends * 0.5), 0)
    from_the_band = np.exp(-np.clip((3.0 - y) / (0.2 + 0.7 * lines**3), 0, None)) * smooth(0.4, 0.9, lines)
    blots = smooth(0.52, 0.72, noise((h, w), 5, seed + 1, 6))
    grime = np.clip(streaks * 0.75 + from_the_band * 0.4 + blots * 0.35, 0, 1)[..., None] * dirt
    bare = smooth(0.56, 0.72, noise((h, w), 9, seed + 2, 7))[..., None] * 0.5
    color = np.array(color, "f4") * 1.7
    held = wall * (color * (1 - bare * 0.75) + np.array([0.42, 0.38, 0.35], "f4") * bare * 0.75)
    held = np.clip(held, 0, 0.9) * (1 - grime) + held * np.array([0.34, 0.30, 0.26], "f4") * grime
    lower = name.lower()
    rough = np.clip(rough * 0.9 - 0.38 * grime[..., 0] - 0.05, 0.12, 1)
    street.look(name, save(f"{lower}.jpg", held, 84), roughness=(save(f"{lower}_rough.jpg", rough, 78), "r"), normal=save(f"{lower}_normal.jpg", normal, 82))
    street.of(name, 3.3)


WALLS = {
    "Concrete": ("concrete_wall_008", 3.2, (0.42, 0.42, 0.42)),
    "Plaster": ("worn_plaster_wall", 3.4, (0.42, 0.42, 0.40)),
    "Brick": ("factory_brick", 2.0, (0.5, 0.46, 0.44)),
    "BluePlaster": ("blue_plaster_weathered", 2.6, (0.40, 0.50, 0.55)),
    "RedPlaster": ("red_plaster_weathered", 2.6, (0.55, 0.40, 0.36)),
    "Cracked": ("worn_cracked_plaster", 2.2, (0.44, 0.40, 0.32)),
    "Facade": ("concrete_tile_facade", 3.0, (0.36, 0.38, 0.42)),
    "Tiled": ("rectangular_facade_tiles", 2.0, (0.34, 0.40, 0.38)),
    "DarkBrick": ("dark_brick_wall", 2.0, (0.60, 0.56, 0.54)),
    "Peeling": ("peeling_painted_wall", 2.4, (0.40, 0.46, 0.40)),
}

DYES = [(0.82, 0.10, 0.12), (0.95, 0.72, 0.10), (0.10, 0.35, 0.80), (0.08, 0.55, 0.30), (0.92, 0.92, 0.88), (0.95, 0.35, 0.60), (0.12, 0.12, 0.16), (0.98, 0.45, 0.08), (0.35, 0.75, 0.85), (0.45, 0.16, 0.55)]
SAYINGS = ["新発売", "お茶", "カレー", "夢", "音楽", "激安", "珈琲", "うまい", "星", "電池", "祭", "猫", "特価", "味噌", "NEO", "MIRAI", "TATO", "HOSHI", "KUMO", "ZERO", "RAMEN", "LIVE", "24H", "SALE"]


def dyed(rng):
    return tuple(int(255 * v) for v in DYES[rng.integers(len(DYES))])


def packages(street: Street):
    """What the shops sell: a sheet of boxes' and cans' fronts, and one of screens."""
    rng = np.random.default_rng(41)
    side = 1024 // GOODS
    sheet = Image.new("RGB", (1024, 1024))
    draw = ImageDraw.Draw(sheet)
    for i in range(GOODS * GOODS):
        x, y = i % GOODS * side, i // GOODS * side
        back, ink = dyed(rng), dyed(rng)
        ink = ink if ink != back else (255, 255, 255)
        draw.rectangle([x, y, x + side, y + side], back)
        kind = rng.integers(4)
        if kind == 0:
            draw.ellipse([x + 24, y + 14, x + side - 24, y + side - 34], ink)
        elif kind == 1:
            draw.rectangle([x, y + 70, x + side, y + side], ink)
        elif kind == 2:
            draw.polygon([(x, y + side), (x + side, y + 40), (x + side, y + side)], ink)
        words(draw, (x + 8, y + 26, x + side - 8, y + 78), SAYINGS[rng.integers(len(SAYINGS))], (250, 250, 245))
        for line in range(3):
            draw.rectangle([x + 22, y + 94 + line * 9, x + side - 22 - rng.integers(0, 40), y + 97 + line * 9], (240, 240, 235))
    goods = np.asarray(sheet, "f4") / 255
    street.look("Goods", save("goods.jpg", goods, 84), roughness=0.4, emissive="./textures/goods.jpg", glow=1.1)

    screens = Image.new("RGB", (1024, 512))
    draw = ImageDraw.Draw(screens)
    for i in range(8):
        x, y = i % 4 * 256, i // 4 * 256
        a, b = np.array(dyed(rng)), np.array(dyed(rng))
        for row in range(256):
            draw.line([(x, y + row), (x + 256, y + row)], tuple(int(v) for v in (a * (1 - row / 256) + b * row / 256) * 0.6))
        for _ in range(26):
            px, py, size = x + rng.integers(8, 236), y + rng.integers(40, 236), int(rng.integers(4, 18))
            draw.rectangle([px, py, min(px + size, x + 252), min(py + size, y + 252)], dyed(rng))
        words(draw, (x + 20, y + 8, x + 236, y + 60), ("GAME OVER", "1UP 09500", "星の戦い", "RACE 7", "ニュース", "TATO TV", "対戦", "READY!")[i], (255, 255, 255))
    street.look("Screens", (0.02, 0.02, 0.02), roughness=0.08, emissive=save("screens.jpg", np.asarray(screens, "f4") / 255, 84), glow=3.0)


def papers(street: Street):
    """A sheet of sixteen posters, wet, torn at the edges and faded."""
    rng = np.random.default_rng(52)
    sheet = Image.new("RGB", (1024, 1408), (190, 184, 170))
    draw = ImageDraw.Draw(sheet)
    for i in range(16):
        x, y = i % 4 * 256, i // 4 * 352
        back, ink, more = dyed(rng), dyed(rng), dyed(rng)
        draw.rectangle([x, y, x + 255, y + 351], back)
        kind = i % 4
        if kind == 0:
            draw.ellipse([x + 38, y + 60, x + 218, y + 240], ink)
            words(draw, (x + 60, y + 90, x + 196, y + 210), SAYINGS[i % 14], more)
        elif kind == 1:
            for k in range(9):
                draw.polygon([(x + 128, y + 150), (x + 255 * (k % 2), y + 40 * k), (x + 255 * (k % 2), y + 40 * k + 22)], ink)
            words(draw, (x + 12, y + 110, x + 244, y + 200), SAYINGS[14 + i % 10], (255, 255, 250))
        elif kind == 2:
            for k in range(6):
                draw.rectangle([x + 20 + 36 * k, y + 220 - int(rng.integers(20, 180)), x + 46 + 36 * k, y + 220], ink if k % 2 else more)
            words(draw, (x + 12, y + 226, x + 244, y + 280), SAYINGS[14 + (i * 3) % 10], (250, 250, 245))
        else:
            draw.rectangle([x + 18, y + 18, x + 238, y + 200], more)
            draw.ellipse([x + 84, y + 40, x + 172, y + 128], (30, 26, 32))
            draw.pieslice([x + 48, y + 118, x + 208, y + 300], 180, 360, (30, 26, 32))
            draw.rectangle([x + 18, y + 201, x + 238, y + 300], back)
            words(draw, (x + 20, y + 206, x + 236, y + 262), SAYINGS[(i * 5) % 14], ink if ink != back else (255, 255, 255))
        for line in range(4):
            draw.rectangle([x + 24, y + 292 + line * 13, x + 232 - int(rng.integers(0, 90)), y + 296 + line * 13], (240, 238, 230))
    held = np.asarray(sheet, "f4") / 255
    worn = noise(held.shape[:2], 22, 53, 6)
    held = held * (0.42 + 0.45 * smooth(0.25, 0.6, worn))[..., None]
    gone = smooth(0.63, 0.65, noise(held.shape[:2], 14, 54, 6))[..., None]
    held = held * (1 - gone) + np.array([0.50, 0.48, 0.44], "f4") * gone * (0.6 + 0.4 * worn[..., None])
    street.look("Posters", save("posters.jpg", held, 84), roughness=0.33)


def shutters(street: Street):
    """Three closed shops' shutters, painted over."""
    h, w = 768, 768
    per = w / 2.8
    for i, (source, tint) in enumerate((("painted_metal_shutter", (0.5, 0.55, 0.6)), ("rusty_metal_shutter", (0.7, 0.62, 0.56)), ("painted_metal_shutter", (0.65, 0.5, 0.42)))):
        rng = np.random.default_rng(60 + i)
        metal = tiled(street.downloads / "t" / f"{source}_Diffuse.jpg", (h, w), 2.2 * per) * np.array(tint, "f4")
        rough = tiled(street.downloads / "t" / f"{source}_Rough.jpg", (h, w), 2.2 * per, True)
        normal = tiled(street.downloads / "t" / f"{source}_nor_gl.jpg", (h, w), 2.2 * per)
        paint, over = Image.new("RGB", (w, h)), Image.new("L", (w, h))
        for k, text in enumerate((("NEON", "KAZE"), ("雷神", "ZERO"), ("TATO", "夜猫"))[i]):
            layer, cover = Image.new("RGB", (w, h)), Image.new("L", (w, h))
            face = font(LATIN if text.isascii() else JAPANESE, 270 if text.isascii() else 330)
            at = (w / 2 + rng.integers(-40, 40), h * (0.36 + 0.36 * k))
            rim, fill, second = dyed(rng), dyed(rng), dyed(rng)
            for stroke, shade in ((34, (10, 10, 14)), (22, rim if rim != fill else (240, 240, 240)), (6, fill)):
                ImageDraw.Draw(layer).text(at, text, font=face, fill=shade, anchor="mm", stroke_width=stroke, stroke_fill=shade)
                ImageDraw.Draw(cover).text(at, text, font=face, fill=235, anchor="mm", stroke_width=stroke, stroke_fill=235)
            held = np.array(layer)
            inside = np.all(held == np.array(fill), axis=-1)
            down = np.linspace(0, 1, h)[:, None]
            held[inside] = (np.array(fill) * (1 - down[..., None]) + np.array(second) * down[..., None]).repeat(w, 1).reshape(h, w, 3)[inside]
            runs = ImageDraw.Draw(cover)
            layer = Image.fromarray(held.astype("u1"))
            ink = ImageDraw.Draw(layer)
            for _ in range(16):
                x, y, long = rng.integers(80, w - 80), int(at[1] + rng.integers(40, 120)), int(rng.integers(30, 130))
                ink.line([(x, y), (x, y + long)], rim, 4)
                runs.line([(x, y), (x, y + long)], 200, 4)
            slant = (1, 0.18, -0.18 * at[1], -0.10, 1, 0.10 * w / 2)
            layer, cover = (each.transform((w, h), Image.AFFINE, slant, Image.BICUBIC).filter(ImageFilter.GaussianBlur(1.2)) for each in (layer, cover))
            paint.paste(layer, mask=cover)
            over.paste(cover, mask=cover)
        cover = (np.asarray(over, "f4") / 255 * smooth(0.18, 0.4, noise((h, w), 18, 70 + i, 6)))[..., None] * 0.92
        held = metal * (1 - cover) + (np.asarray(paint, "f4") / 255) ** 1.2 * 0.75 * cover
        held *= 1 - 0.6 * smooth(0.5, 0.75, noise((h, w), 5, 80 + i, 6))[..., None]
        street.look(f"Shutter{i}", save(f"shutter{i}.jpg", held, 84), roughness=(save(f"shutter{i}_rough.jpg", np.clip(rough * 0.8, 0.15, 1), 78), "r"), normal=save(f"shutter{i}_normal.jpg", normal, 82))


def vending_pictures(street: Street):
    rng = np.random.default_rng(90)
    for i, (back, name) in enumerate((((200, 214, 226), "つめたい"), ((190, 24, 30), "HOSHI COLA"), ((20, 70, 150), "KUMO WATER"))):
        w, h = 400, 740
        face = Image.new("RGB", (w, h), back)
        draw = ImageDraw.Draw(face)
        words(draw, (20, 14, w - 20, 84), name, (250, 250, 250) if i else (20, 60, 160))
        draw.rectangle([18, 96, w - 18, 520], (244, 248, 250))
        for shelf in range(4):
            for k in range(9):
                x, y = 28 + k * 39, 112 + shelf * 102
                can = dyed(rng)
                draw.rounded_rectangle([x, y, x + 30, y + 70], 6, can)
                draw.rectangle([x + 4, y + 24, x + 26, y + 44], dyed(rng))
                draw.rectangle([x + 6, y + 76, x + 24, y + 84], (40, 170, 255) if rng.random() < 0.8 else (255, 60, 40))
        draw.rectangle([28, 545, 150, 600], (30, 32, 36))
        draw.rectangle([w - 90, 540, w - 40, 610], (60, 64, 70))
        draw.rectangle([60, 640, w - 60, 712], (18, 18, 20))
        held = np.asarray(face, "f4") / 255
        lit = np.ones((h, w, 1), "f4") * 0.18
        lit[8:526] = 1.0
        street.look(f"Vending{i}", save(f"vending{i}.jpg", held, 84), roughness=0.18, emissive=save(f"vending{i}_lit.jpg", held * lit, 80), glow=2.6)


# --------------------------------------------------------------------------- shapes


def goods_box(pieces: Pieces, low, high, number):
    """A package: one of the sheet's fronts on each of its sides."""
    x, y = number % GOODS / GOODS, 1 - (number // GOODS + 1) / GOODS
    e = 1 / GOODS
    first = len(pieces.st)
    pieces.box(low, high)
    pieces.st[first:] = [(x + a * e, y + b * e) for _ in range(6) for a, b in ((0.02, 0.02), (0.98, 0.02), (0.98, 0.98), (0.02, 0.98))]


def room(tone):
    """A shop's floor, back, sides and ceiling with lamps, open to the street between tiled piers."""
    parts = {name: Pieces(1.5) for name in ("Tiles", "Metal", "Concrete", tone, "ShopLamp", "ShopFloor", "Goods")}
    half, deep, top = BAY / 2, -3.0, 3.35
    for side in (-1, 1):
        low, high = sorted((side * half, side * (half - 0.28)))
        parts["Tiles"].box((low, 0, -0.2), (high, SHOP - 0.9, 0.05))
        parts[tone].face(*((side * (half - 0.04), y, z) for y, z in ((0, deep), (0, -0.2), (top, -0.2), (top, deep))), [(0, 0), (1, 0), (1, 1), (0, 1)])
    parts["Concrete"].box((-half, top, deep), (half, SHOP, 0.12))
    parts[tone].face((-half, 0, deep), (half, 0, deep), (half, top, deep), (-half, top, deep), [(0, 0), (1, 0), (1, 1), (0, 1)])
    parts["ShopFloor"].face((-half, 0.15, 0.02), (half, 0.15, 0.02), (half, 0.15, deep), (-half, 0.15, deep))
    for z in (-0.7, -1.9):
        parts["ShopLamp"].box((-half + 0.4, top - 0.09, z - 0.09), (half - 0.4, top - 0.03, z + 0.09))
    for at in (-half + 0.31, half - 0.31):
        parts["Metal"].box((at - 0.035, 0.15, -0.14), (at + 0.035, top, -0.06))
    parts["Metal"].box((-half + 0.28, 2.62, -0.14), (half - 0.28, 2.69, -0.06))
    return parts


def shelves(parts, rng, low, high, z, levels, deep=0.34, fill=0.93):
    """A rack from x `low` to `high` whose shelves stand full."""
    parts["Metal"].box((low, 0.15, z - 0.02), (high, levels[-1] + 0.42, z))
    for y in levels:
        parts["Metal"].box((low, y - 0.025, z), (high, y, z + deep))
        x = low + 0.02
        while x < high - 0.1:
            number, wide, tall = int(rng.integers(GOODS * GOODS)), rng.uniform(0.07, 0.2), rng.uniform(0.12, 0.33)
            for _ in range(int(rng.integers(1, 4))):
                if x + wide > high:
                    break
                if rng.random() < fill:
                    goods_box(parts["Goods"], (x, y, z + deep - 0.12 - rng.uniform(0, 0.05)), (x + wide * 0.94, y + tall, z + deep - 0.01), number)
                x += wide
            x += rng.uniform(0, 0.04)


def shops(street: Street):
    """The shapes of the bays at the street; answers how many there are."""
    for name, tone in (("InsideWarm", (1.0, 0.70, 0.42)), ("InsideCold", (0.70, 0.95, 1.0)), ("InsidePink", (0.62, 0.16, 0.46))):
        h = np.linspace(0, 1, 256)[:, None]
        held = (0.85 - 0.62 * h**0.7) * (0.6 + 0.4 * noise((256, 256), 6, 5))
        held = held[..., None] * np.array(tone, "f4")
        street.look(name, save(f"{name.lower()}.jpg", held), roughness=0.6, emissive=f"./textures/{name.lower()}.jpg", glow=1.2)
    street.look("ShopLamp", (0.5, 0.5, 0.5), emissive=(9, 8.6, 7.6))
    street.look("ShopFloor", (0.16, 0.15, 0.14), roughness=0.16)
    street.look("Counter", (0.20, 0.09, 0.045), roughness=0.32)
    street.look("ChromeEdge", (0.6, 0.6, 0.62), roughness=0.16, metallic=1.0)
    street.look("CurtainCloth", (0.05, 0.07, 0.22), roughness=0.9)
    street.look("CurtainRed", (0.42, 0.03, 0.03), roughness=0.9)
    made = []
    for i in range(3):
        parts = {name: Pieces(1.5) for name in ("Tiles", "Metal", "Concrete", f"Shutter{i}")}
        half = BAY / 2
        for side in (-1, 1):
            low, high = sorted((side * half, side * (half - 0.28)))
            parts["Tiles"].box((low, 0, -0.2), (high, SHOP - 0.9, 0.05))
        parts["Concrete"].box((-half, SHOP - 0.95, -0.2), (half, SHOP, 0.12))
        parts["Metal"].box((-half + 0.28, 2.95, -0.2), (half - 0.28, 3.35, -0.02))
        parts[f"Shutter{i}"].face((-half + 0.28, 0, -0.12), (half - 0.28, 0, -0.12), (half - 0.28, 2.95, -0.12), (-half + 0.28, 2.95, -0.12), [(0, 0), (1, 0), (1, 1), (0, 1)])
        made.append(parts)
    levels = (0.35, 0.78, 1.2, 1.62, 2.04)
    for i, tone in enumerate(("InsideCold", "InsideWarm")):
        rng = np.random.default_rng(100 + i)
        parts = room(tone)
        shelves(parts, rng, -1.6, 1.6, -2.95, levels)
        shelves(parts, rng, -1.3, -0.15 + 0.3 * i, -1.35, levels[:3])
        shelves(parts, rng, 0.45 + 0.3 * i, 1.35, -0.75, levels[:3 - i])
        made.append(parts)
    # A noodle bar: its counter, stools, bowls and jars, and a curtain over the door.
    rng = np.random.default_rng(110)
    parts = room("InsideWarm")
    shelves(parts, rng, -1.6, 1.6, -2.95, levels[2:], fill=0.7)
    parts["Counter"] = Pieces(1.0)
    parts["Counter"].box((-1.4, 0.15, -1.45), (1.4, 1.05, -1.25))
    parts["Counter"].box((-1.45, 1.05, -1.6), (1.45, 1.1, -1.0))
    for x in (-1.05, -0.35, 0.35, 1.05):
        parts["Metal"].tube([(x, 0.15, -0.62), (x, 0.72, -0.62)], 0.03, 8)
        parts["Counter"].loft([((x, 0.72, -0.62), 0.16, 0.16), ((x, 0.79, -0.62), 0.17, 0.17)], 14)
        parts["Goods"].loft([((x, 1.1, -1.18), 0.05, 0.05), ((x, 1.17, -1.18), 0.1, 0.1)], 12)
    parts["CurtainRed"] = Soft(soft("curtain", (0, 2.62, 0.0), size=(1.2, 1, 1)))
    made.append(parts)
    # An arcade: two rows of cabinets, their screens lit.
    parts = room("InsidePink")
    parts["Screens"], parts["Cabinet"] = Pieces(1.0), Pieces(1.0)
    street.look("Cabinet", (0.03, 0.03, 0.05), roughness=0.22)
    for row, z in enumerate((-2.55, -1.05)):
        for k in range(4 if row == 0 else 3):
            x = -1.2 + k * 0.8 + (0.0 if row == 0 else 0.1)
            parts["Cabinet"].box((x - 0.33, 0.15, z - 0.36), (x + 0.33, 1.95, z - 0.05))
            parts["Cabinet"].box((x - 0.33, 0.15, z - 0.05), (x + 0.33, 1.0, z + 0.32))
            n = (k * 3 + row) % 8
            u, v = n % 4 / 4, 0.5 - n // 4 * 0.5
            parts["Screens"].face((x - 0.28, 1.05, z + 0.02), (x + 0.28, 1.05, z + 0.02), (x + 0.28, 1.58, z - 0.045), (x - 0.28, 1.58, z - 0.045), [(u + a * 0.25, v + b * 0.5) for a, b in ((0.02, 0.02), (0.98, 0.02), (0.98, 0.98), (0.02, 0.98))])
            goods_box(parts["Goods"], (x - 0.32, 1.66, z - 0.06), (x + 0.32, 1.92, z - 0.03), (n * 7) % 64)
    made.append(parts)
    # Televisions and radios, all of them on.
    rng = np.random.default_rng(130)
    parts = room("InsideCold")
    parts["Screens"], parts["Cabinet"] = Pieces(1.0), Pieces(1.0)
    for level, y in enumerate((0.45, 1.1, 1.75)):
        parts["Metal"].box((-1.35, y - 0.03, -1.0), (1.35, y, -0.35))
        x = -1.32
        while x < 1.0:
            wide = rng.uniform(0.42, 0.75)
            wide = min(wide, 1.33 - x)
            tall = wide * 0.62
            parts["Cabinet"].box((x, y, -0.8), (x + wide - 0.03, y + tall, -0.42))
            n = int(rng.integers(8))
            u, v = n % 4 / 4, 0.5 - n // 4 * 0.5
            parts["Screens"].face((x + 0.03, y + 0.03, -0.415), (x + wide - 0.06, y + 0.03, -0.415), (x + wide - 0.06, y + tall - 0.03, -0.415), (x + 0.03, y + tall - 0.03, -0.415), [(u + a * 0.25, v + b * 0.5) for a, b in ((0.02, 0.02), (0.98, 0.02), (0.98, 0.98), (0.02, 0.98))])
            x += wide
    made.append(parts)
    # A laundry of round-doored machines.
    parts = room("InsideCold")
    del parts["Goods"]
    street.look("Enamel", (0.72, 0.74, 0.76), roughness=0.2)
    parts["Enamel"], parts["ChromeEdge"], parts["Cabinet"] = Pieces(1.0), Pieces(1.0), Pieces(1.0)
    for y in (0.15, 1.12):
        for k in range(4):
            x = -1.35 + k * 0.7
            parts["Enamel"].box((x, y, -2.3), (x + 0.66, y + 0.93, -1.6))
            ring = [(x + 0.33 + 0.23 * math.cos(a), y + 0.42 + 0.23 * math.sin(a), -1.585) for a in np.linspace(0, 2 * math.pi, 21)]
            parts["ChromeEdge"].tube(ring, 0.03, 6)
            parts["Cabinet"].box((x + 0.17, y + 0.26, -1.6), (x + 0.49, y + 0.58, -1.592))
    made.append(parts)
    for i, parts in enumerate(made):
        street.shape(f"shop_{i}", {name: pieces for name, pieces in parts.items() if not isinstance(pieces, Pieces) or pieces.faces})
    return len(made)


def tarp(street: Street):
    """A worn sheet of woven plastic: the creases of how it was folded, wrinkles between them, and grime."""
    size = 768
    y, x = np.mgrid[:size, :size] / size
    wrinkles = sum(np.abs(noise((size, size), 5 * 2**k, 60 + k) - 0.5) * 0.6**k for k in range(4))
    fold = lambda at, count: np.exp(-(((at * count + 0.5) % 1 - 0.5) / 0.022) ** 2)
    height = 9.0 * (0.35 - wrinkles) + 2.2 * np.maximum(fold(x, 6), fold(y, 5))
    way = np.stack([np.roll(height, 1, 1) - np.roll(height, -1, 1), np.roll(height, -1, 0) - np.roll(height, 1, 0), np.full_like(height, 0.42)], -1)
    way /= np.linalg.norm(way, axis=-1, keepdims=True)
    grime = np.clip(1.6 * noise((size, size), 4, 70) * noise((size, size), 23, 71) + 0.35 * np.maximum(fold(x, 6), fold(y, 5)), 0, 1)[..., None]
    color = np.array((0.02, 0.055, 0.105)) * (1 - 0.75 * grime) + np.array((0.035, 0.03, 0.026)) * 0.75 * grime
    rough = np.repeat(0.28 + 0.5 * grime, 3, -1)
    street.look("Tarp", save("tarp.jpg", color**0.45, 90), roughness=(save("tarp_rough.jpg", rough), "g"), normal=save("tarp_normal.jpg", way * 0.5 + 0.5, 92))


def soft_shapes(street: Street):
    """The shapes of what hangs, grows and lies about."""
    rng = np.random.default_rng(140)
    for i, dye in enumerate(((0.62, 0.62, 0.58), (0.45, 0.05, 0.06), (0.05, 0.12, 0.34), (0.55, 0.36, 0.08), (0.06, 0.24, 0.20))):
        street.look(f"Cloth{i}", dye, roughness=0.92)
    for i, dye in enumerate(((0.36, 0.03, 0.035), (0.03, 0.12, 0.26), (0.03, 0.17, 0.11))):
        stripes = np.ones((64, 512, 3), "f4") * np.array(dye, "f4") ** 0.45
        stripes[:, (np.arange(512) // 32) % 2 == 0] = (0.78, 0.76, 0.70)
        street.look(f"Awning{i}", save(f"awning{i}.jpg", stripes * (0.75 + 0.25 * noise((64, 512), 6, i))[..., None]), roughness=0.7)
        street.shape(f"awning_{i}", {f"Awning{i}": Soft(soft(f"awning{i % 2}", (0, 0, 0)))})
    hues = np.zeros((160, 64, 3), "f4")
    for k, green in enumerate(((0.10, 0.26, 0.05), (0.14, 0.34, 0.06), (0.07, 0.20, 0.06), (0.22, 0.36, 0.08), (0.12, 0.28, 0.10))):
        rows = np.linspace(1.15, 0.6, 32)[:, None, None]
        hues[160 - 32 * (k + 1) : 160 - 32 * k] = np.array(green, "f4") ** 0.45 * rows
    hues[:, 30:34] *= 1.2
    street.look("Leaves", save("leaves.jpg", np.clip(hues, 0, 1), 92), roughness=0.38)
    street.look("Clay", (0.24, 0.085, 0.045), roughness=0.75)
    street.look("Litter", (0.55, 0.52, 0.46), roughness=0.55)
    street.look("Tin", (0.5, 0.5, 0.52), roughness=0.25, metallic=0.9)
    tarp(street)
    kinds = ("shirt", "towel", "trousers", "sheet")
    for i in range(4):
        hung, at = {f"Cloth{k}": [] for k in range(5)}, -1.35
        while at < 1.25:
            name = kinds[rng.integers(4)]
            wide = {"shirt": 0.72, "towel": 0.58, "trousers": 0.52, "sheet": 1.25}[name]
            if at + wide > 1.5:
                name, wide = "towel", 0.58
            hung[f"Cloth{rng.integers(5)}"].append(soft(name, (at + wide / 2, 2.05, 0.82), (0, 180 * int(rng.integers(2)), 0), rng.uniform(0.85, 1.0)))
            at += wide + rng.uniform(0.03, 0.25)
        parts = {look: Soft(*placed) for look, placed in hung.items() if placed}
        parts["Metal"] = Pieces().tube([(-1.6, 2.06, 0.82), (0, 2.05, 0.82), (1.6, 2.06, 0.82)], 0.012, 6)
        street.shape(f"washing_{i}", parts)
    for i in range(3):
        pot = Pieces().loft([((0, 0, 0), 0.09, 0.09), ((0, 0.18, 0), 0.13, 0.13), ((0, 0.2, 0), 0.14, 0.14)], 14)
        street.shape(f"plant_{i}", {"Leaves": Soft(soft(f"plant{i}", (0, 0.17, 0))), "Clay": pot})
    for i in range(3):
        n = i * 5 + 2
        street.shape(f"paper_{i}", {"Posters" if i != 1 else "Litter": Soft(soft(f"paper{i}", part=(n % 4 / 4, 1 - (n // 4 + 1) / 4, n % 4 / 4 + 0.25, 1 - n // 4 / 4)))})
    for i in range(2):
        street.shape(f"crumpled_{i}", {"Litter": Soft(soft(f"crumpled{i}"))})
    for i in range(4):
        n = int(rng.integers(GOODS * GOODS))
        part = (n % GOODS / GOODS, 1 - (n // GOODS + 1) / GOODS, (n % GOODS + 1) / GOODS, 1 - n // GOODS / GOODS)
        street.shape(f"can_{i}", {"Goods": Soft(soft("can_crushed" if i % 2 else "can", (0, 0.033, 0.06), (90, 0, 0), part=part))})
    street.shape("cup_0", {"Enamel": Soft(soft("cup", (0, 0.047, 0.05), (90, 0, 0)))})
    street.shape("bottle_0", {"Tin": Soft(soft("bottle", (0, 0.034, 0.1), (90, 0, 0)))})
    crates = Pieces(0.6)
    crates.box((-0.68, 0, -0.27), (-0.02, 0.69, 0.27))
    street.shape("tarp_0", {"Tarp": Soft(soft("tarp")), "Counter": crates})


def bicycle(street: Street):
    parts = {name: Pieces() for name in ("Metal", "ChromeEdge", "BikePaint", "Rubber")}
    street.look("BikePaint", (0.04, 0.16, 0.18), roughness=0.25)
    street.look("Rubber", (0.015, 0.015, 0.016), roughness=0.7)
    r = 0.33
    for z in (-0.52, 0.52):
        ring = lambda size: [(0, r + size * math.sin(a), z + size * math.cos(a)) for a in np.linspace(0, 2 * math.pi, 25)]  # noqa: B023
        parts["Rubber"].tube(ring(r - 0.018), 0.018, 6)
        parts["ChromeEdge"].tube(ring(r - 0.04), 0.008, 4)
        for k in range(9):
            a = k * math.pi / 9
            parts["ChromeEdge"].tube([(0, r - (r - 0.04) * math.sin(a), z - (r - 0.04) * math.cos(a)), (0, r, z), (0, r + (r - 0.04) * math.sin(a), z + (r - 0.04) * math.cos(a))], 0.002, 3)
    frame = parts["BikePaint"]
    for line in (((0, 0.33, 0.52), (0, 0.29, 0.1)), ((0, 0.29, 0.1), (0, 0.8, 0.24)), ((0, 0.33, 0.52), (0, 0.72, 0.22)), ((0, 0.29, 0.1), (0, 0.62, -0.36)), ((0, 0.42, 0.13), (0, 0.72, -0.38)), ((0, 0.33, -0.52), (0, 0.9, -0.34))):
        frame.tube([line[0], tuple((np.array(line[0]) + line[1]) / 2), line[1]], 0.017, 8)
    parts["ChromeEdge"].tube([(-0.28, 0.98, -0.2), (-0.2, 1.0, -0.34), (0, 0.95, -0.36), (0.2, 1.0, -0.34), (0.28, 0.98, -0.2)], 0.012, 8)
    parts["Rubber"].box((-0.07, 0.82, 0.13), (0.07, 0.88, 0.37))
    for x in np.linspace(-0.17, 0.17, 6):
        parts["Metal"].tube([(x, 0.95, -0.42), (x, 0.7, -0.45), (x, 0.7, -0.7), (x, 0.95, -0.74)], 0.005, 4)
    for y in (0.72, 0.83, 0.95):
        parts["Metal"].tube([(-0.18, y, -0.43), (0.18, y, -0.43), (0.18, y, -0.74), (-0.18, y, -0.74), (-0.18, y, -0.43)], 0.006, 4)
    parts["Metal"].tube([(0.05, 0.3, 0.2), (0.12, 0.15, 0.22), (0.18, 0.01, 0.24)], 0.01, 6)
    street.shape("bicycle", parts)


def stands(street: Street):
    """Vending machines, boards of offers and cones."""
    vending_pictures(street)
    for i in range(3):
        body, face = Pieces(), Pieces()
        body.box((-0.5, 0.06, -0.72), (0.5, 1.85, -0.012))
        face.face((-0.49, 0.07, 0), (0.49, 0.07, 0), (0.49, 1.84, 0), (-0.49, 1.84, 0), [(0, 0), (1, 0), (1, 1), (0, 1)])
        street.shape(f"vending_{i}", {("Enamel", "BikePaint", "CurtainCloth")[i]: body, f"Vending{i}": face})
    for i in range(2):
        frame, face = Pieces(), Pieces()
        n = (3, 9)[i]
        at = [(n % 4 / 4 + a * 0.25, 1 - (n // 4 + 1) / 4 + b * 0.25) for a, b in ((0, 0), (1, 0), (1, 1), (0, 1))]
        face.face((-0.27, 0.12, 0.22), (0.27, 0.12, 0.22), (0.27, 0.88, 0.03), (-0.27, 0.88, 0.03), at)
        face.face((0.27, 0.12, -0.22), (-0.27, 0.12, -0.22), (-0.27, 0.88, -0.03), (0.27, 0.88, -0.03), at)
        for x in (-0.29, 0.29):
            for side in (-1, 1):
                frame.tube([(x, 0, side * 0.25), (x, 0.46, side * 0.14), (x, 0.92, side * 0.02)], 0.015, 6)
        street.shape(f"board_{i}", {"Posters": face, "Metal": frame})
    street.look("ConeOrange", (0.75, 0.11, 0.02), roughness=0.45)
    cone = Pieces().loft([((0, 0.03, 0), 0.15, 0.15), ((0, 0.3, 0), 0.09, 0.09), ((0, 0.68, 0), 0.03, 0.03)], 16)
    cone.box((-0.19, 0, -0.19), (0.19, 0.035, 0.19))
    band = Pieces().loft([((0, 0.36, 0), 0.083, 0.083), ((0, 0.5, 0), 0.063, 0.063)], 16)
    street.shape("cone", {"ConeOrange": cone, "Enamel": band})


# --------------------------------------------------------------------------- where it all is


def place(street: Street, shape, at, turn=0.0, size=1.0, tilt=(0.0, 0.0)):
    street.prop("made", shape, at, turn, size, tilt)


def on_the_ground(street: Street):
    rng = np.random.default_rng(150)
    litter = [("paper_0", 0.2), ("paper_1", 0.14), ("paper_2", 0.14), ("crumpled_0", 0.11), ("crumpled_1", 0.1), ("can_0", 0.05), ("can_1", 0.06), ("can_2", 0.04), ("can_3", 0.05), ("cup_0", 0.07), ("bottle_0", 0.04)]
    names, shares = [n for n, _ in litter], [s for _, s in litter]
    for _ in range(300):
        side = rng.choice((-1, 1))
        z = 13 - rng.exponential(16)
        where = rng.random()
        # Wind and water leave it in the gutter and against the walls, and some on the road.
        if where < 0.42:
            x, y = CURB - abs(rng.normal(0, 0.16)) - 0.03, 0.004
        elif where < 0.84:
            x, y = 8.85 - abs(rng.normal(0, 0.3)), CURB_HEIGHT + 0.004
        else:
            x, y = rng.uniform(2.6, 5.5), 0.004
        place(street, rng.choice(names, p=shares), (side * x, y, z), rng.uniform(0, 360), rng.uniform(0.85, 1.3))
    for x, z, turn, lean in ((-8.35, -10.9, 6, 7), (-8.3, -11.55, -5, 7), (-8.42, -12.1, 11, 7), (8.4, -11.6, 175, -7), (8.35, -12.3, 186, -7), (6.4, -4.4, 2, -5), (-6.4, -5.2, -4, 6), (-8.4, -24.6, 2, 7), (8.4, -31, 180, -7)):
        place(street, "bicycle", (x, CURB_HEIGHT, z), turn, 1.0, (0.0, lean))
    for side, z, kinds in ((-1, 6.6, (0, 1)), (1, -3.9, (1, 2, 0)), (-1, -17.0, (2, 0)), (1, -27.3, (0, 1))):
        for k, kind in enumerate(kinds):
            place(street, f"vending_{kind}", (side * 8.18, CURB_HEIGHT, z - 1.06 * k), 90 if side < 0 else -90)
    for i, (x, z, turn) in enumerate(((-8.25, 4.25, 60), (8.25, 2.7, -40), (-8.25, -6.5, 75), (8.25, -10.3, -70), (-8.25, -19.1, 80), (8.25, -23, -60))):
        place(street, f"board_{i % 2}", (x, CURB_HEIGHT, z), turn)
    for x, y, z, tilt in ((2.7, 0, 3.6, 0), (3.5, 0, 3.9, 0), (3.2, 0.14, 2.9, 86), (-5.4, 0, -4.4, 0), (5.3, 0, -13.4, 0), (5.2, 0, -14.6, 0)):
        place(street, "cone", (x, y, z), 31 * x, 1.0, (tilt, 0.0))
    place(street, "tarp_0", (-8.45, CURB_HEIGHT, -4.9), 84)
    place(street, "tarp_0", (8.5, CURB_HEIGHT, -20.8), -80, 1.1)
    for i in range(34):
        side = rng.choice((-1, 1))
        z = 12 - 48 * rng.random()
        for k in range(int(rng.integers(1, 4))):
            place(street, f"plant_{rng.integers(3)}", (side * (8.66 - 0.12 * k), CURB_HEIGHT, z - 0.33 * k), rng.uniform(0, 360), rng.uniform(0.9, 1.7))
    # Posters, in rows and over each other, on the piers and the cabinets.
    posters = Pieces()
    for side in (-1, 1):
        for i in range(26):
            z = 16 - BAY * i
            for _ in range(int(rng.integers(0, 4))):
                n, wide = int(rng.integers(16)), rng.uniform(0.3, 0.44)
                high, y, at = wide * 1.375, rng.uniform(0.75, 2.2), z + rng.uniform(-0.12, 0.12)
                x, lean = side * (8.94 - 0.002 * rng.integers(1, 6)), rng.normal(0, 0.03)
                # Read from the street, its first corner is at the left.
                across = side * wide / 2
                corners = [(x, y, at - across), (x, y + lean * wide, at + across), (x, y + high + lean * wide, at + across + lean * high), (x, y + high, at - across + lean * high)]
                posters.face(*corners, [(n % 4 / 4 + a * 0.25, 1 - (n // 4 + 1) / 4 + b * 0.25) for a, b in ((0, 0), (1, 0), (1, 1), (0, 1))])
    posters.write(street.stage, "/Street/Built/Posters", "/Street/Looks/Posters")


def life(street: Street):
    on_the_ground(street)
