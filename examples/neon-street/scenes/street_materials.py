# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Gives the street's looks their MaterialX surfaces: wet ground, clear-coated paint, leather, cloth, skin,
worn metal and glass tubes.

    python street_materials.py

It reads the pictures and numbers each look of `neon_street.usda` and of `props/made` already has and writes
the look's OpenPBR surface as `materials/LOOK.mtlx`, which the look then names beside its Preview Surface.
The looks of one kind differ only in their pictures and numbers, so they share one shader; each has a
document of its own because a shader is written with the names of its document's nodes. It needs `usd-core`
and, for the tiling pictures it draws the first time, `numpy` and `Pillow`."""

from __future__ import annotations

import re
from pathlib import Path

HERE = Path(__file__).parent


class Graph:
    """The nodes of one look's document."""

    def __init__(self):
        self.lines: list[str] = []

    def node(self, category, name, kind, **inputs):
        """A node, each input a number, a tuple, a picture's file, or the `Fed` output of another node."""
        self.lines.append(f'  <{category} name="{name}" type="{kind}">')
        for given, value in inputs.items():
            self.lines.append("    " + written(given.rstrip("_"), value))
        self.lines.append(f"  </{category}>")
        return Fed(name, kind)

    def picture(self, name, kind, file, tiles: float | tuple[float, float] = 1.0, srgb=False):
        place = self.node("texcoord", f"{name}_st", "vector2")
        placed = self.node("multiply", f"{name}_at", "vector2", in1=place, in2=tiles if isinstance(tiles, tuple) else (tiles, tiles))
        return self.node("image", name, kind, file=File(file, srgb), texcoord=placed)

    def between(self, name, value, low, high):
        """1 where `value` is under `low`, 0 past `high`."""
        rising = self.node("smoothstep", f"{name}_rising", "float", in_=value, low=low, high=high)
        return self.node("subtract", name, "float", in1=1.0, in2=rising)

    def mix(self, name, kind, over, under, share):
        return self.node("mix", name, kind, fg=over, bg=under, mix=share)

    def times(self, name, kind, a, b):
        return self.node("multiply", name, kind, in1=a, in2=b)

    def bumped(self, name, normals, detail, strength):
        """The normals of a picture with `strength` of a tiling one's laid over them, as directions."""
        off = self.node("subtract", f"{name}_off", "vector3", in1=detail, in2=(0.5, 0.5, 1.0))
        part = self.times(f"{name}_part", "vector3", off, strength)
        both = self.node("add", f"{name}_both", "vector3", in1=normals, in2=part)
        return self.node("normalmap", name, "vector3", in_=both)

    def document(self, **surface):
        self.node("open_pbr_surface", "surface", "surfaceshader", **surface)
        self.lines += ['  <surfacematerial name="look" type="material">',
                       '    <input name="surfaceshader" type="surfaceshader" nodename="surface" />', "  </surfacematerial>"]
        body = "\n".join(self.lines)
        return f'<?xml version="1.0"?>\n<materialx version="1.39" fileprefix="../textures/">\n{body}\n</materialx>\n'


class Fed:
    def __init__(self, name, kind):
        self.name, self.kind = name, kind


class File:
    def __init__(self, name, srgb):
        self.name, self.srgb = name, srgb


class Color(tuple):
    pass


class Index(int):
    pass


def written(name, value):
    if isinstance(value, Fed):
        return f'<input name="{name}" type="{value.kind}" nodename="{value.name}" />'
    if isinstance(value, File):
        return f'<input name="{name}" type="filename" value="{value.name}"{" colorspace=" + chr(34) + "srgb_texture" + chr(34) if value.srgb else ""} />'
    if isinstance(value, Index):
        return f'<input name="{name}" type="integer" value="{int(value)}" />'
    if isinstance(value, tuple):
        kind = "color3" if isinstance(value, Color) else f"vector{len(value)}"
        return f'<input name="{name}" type="{kind}" value="{", ".join(f"{v:g}" for v in value)}" />'
    return f'<input name="{name}" type="float" value="{value:g}" />'


# ---------------------------------------------------------------------------- the kinds of surface


def pictures_of(g, look):
    """The color, roughness, metal and normals every kind starts from: the look's own pictures, or a
    white or flat picture times its numbers, so that all looks of a kind have the same nodes."""
    color = g.picture("color", "color3", look["color"] or "white.png", srgb=True)
    color = g.times("tinted", "color3", color, g.node("constant", "tint", "color3", value=Color(look["tint"])))
    held = g.picture("held", "vector3", look["rough"] or "white.png")
    rough = g.node("dotproduct", "rough_of", "float", in1=held, in2=look["rough_of"])
    metal = g.node("dotproduct", "metal_of", "float", in1=held, in2=look["metal_of"])
    return color, rough, metal, g.picture("normals", "vector3", look["normal"] or "flat.png")


def glow_of(g, look):
    """What shines out of a look with a picture of its glow, and of one without, nothing."""
    return dict(emission_luminance=1.0, emission_color=g.times("glow", "color3", g.picture("glow_picture", "color3", look["glows"] or "white.png", srgb=True),
                                                               g.node("constant", "glow_tint", "color3", value=Color(look["glows_tint"]))))


def wet_ground(look, damp=0.75, stones=1.0):
    """Asphalt or concrete under water. The look's roughness picture tells how deep: the smoothest is a
    puddle, still and flat over the stones, and the damp ground around it wears a film that follows them."""
    g = Graph()
    color, rough, _, normals = pictures_of(g, look)
    puddle = g.between("puddle", rough, 0.03, 0.17)
    film = g.between("film", rough, 0.15, 0.62)
    grain = g.picture("grain", "vector3", "asphalt_grain.jpg", tiles=look["tiles"])
    stone = g.bumped("stone", normals, grain, stones)
    wet = g.node("max", "wet", "float", in1=puddle, in2=g.times("film_part", "float", film, damp))
    still = g.mix("still", "vector3", g.node("constant", "flat", "vector3", value=(0.5, 0.5, 1.0)), normals, g.mix("stillness", "float", 1.0, 0.55, puddle))
    return g.document(base_color=color, base_diffuse_roughness=0.6,
                      specular_roughness=g.mix("under", "float", 0.6, g.node("max", "dry", "float", in1=rough, in2=0.42), puddle), specular_ior=1.5,
                      geometry_normal=stone, coat_weight=wet, coat_ior=1.33, coat_darkening=0.0,
                      coat_roughness=g.mix("skin", "float", 0.02, 0.17, puddle), geometry_coat_normal=g.node("normalmap", "still_way", "vector3", in_=still))


def rained_wall(look, streaked=0.8):
    """Masonry that rain runs down: darker and shinier where it is wet, in streaks, and matte between them."""
    g = Graph()
    color, rough, metal, normals = pictures_of(g, look)
    ran = g.node("extract", "ran", "float", in_=g.picture("streaks", "color3", "rain_streaks.jpg", tiles=look["tiles"]), index=Index(0))
    wet = g.times("wet", "float", ran, streaked)
    return g.document(base_color=g.mix("soaked", "color3", g.times("dark", "color3", color, 0.72), color, wet), base_metalness=metal, base_diffuse_roughness=0.6,
                      specular_roughness=rough, geometry_normal=g.node("normalmap", "way", "vector3", in_=normals), coat_weight=g.times("film", "float", wet, 0.8),
                      coat_ior=1.33, coat_darkening=0.0, coat_roughness=0.12)


def lit_glass(look, beads=0.35):
    """What glows behind a pane, a sign, a screen or a window: the glass mirrors the street, less so where it
    is smeared, and beads of rain stand on it."""
    g = Graph()
    color, rough, metal, normals = pictures_of(g, look)
    smear = g.node("extract", "smear", "float", in_=g.picture("handled", "color3", "handled.jpg", tiles=look["tiles"] * 0.5), index=Index(0))
    bead = g.picture("bead", "vector3", "beads.png", tiles=look["tiles"])
    return g.document(base_color=color, base_metalness=metal, specular_roughness=g.node("max", "behind", "float", in1=rough, in2=0.4),
                      geometry_normal=g.node("normalmap", "way", "vector3", in_=normals), coat_weight=1.0, coat_ior=1.5, coat_darkening=0.0,
                      coat_roughness=g.times("smeared", "float", smear, 0.16), geometry_coat_normal=g.bumped("beaded", normals, bead, beads), **glow_of(g, look))


def coated_paint(look, flakes=0.10, beads=0.5):
    """Paint with metal flakes in it under a clear coat that rain stands on in beads."""
    g = Graph()
    color, rough, metal, normals = pictures_of(g, look)
    flake = g.picture("flake", "vector3", "flakes.png", tiles=look["tiles"] * 4)
    bead = g.picture("bead", "vector3", "beads.png", tiles=look["tiles"])
    return g.document(base_color=color, base_metalness=metal, specular_roughness=g.node("max", "paint", "float", in1=rough, in2=0.22),
                      geometry_normal=g.bumped("flaked", normals, flake, flakes), coat_weight=1.0, coat_ior=1.5, coat_roughness=0.03, coat_darkening=0.4,
                      geometry_coat_normal=g.bumped("beaded", normals, bead, beads), **glow_of(g, look))


def leather(look, grained=0.9, beads=0.35):
    """Leather: its own grain over the seams and folds of the look's normals, waxed and wet. Skin and what is
    metal in the same picture stay as they are."""
    g = Graph()
    color, rough, metal, normals = pictures_of(g, look)
    worn = g.node("extract", "worn", "float", in_=g.picture("parts", "color3", look["parts"]), index=Index(0))
    grain = g.picture("grain", "vector3", "leather_grain.png", tiles=look["tiles"])
    bead = g.picture("bead", "vector3", "beads.png", tiles=look["tiles"] * 0.6)
    waxed = g.times("waxed", "float", worn, 0.45)
    return g.document(base_color=g.mix("dyed", "color3", g.node("multiply", "dye", "color3", in1=color, in2=look["dye"]), color, worn), base_metalness=metal,
                      specular_roughness=g.mix("polished", "float", g.times("smoother", "float", rough, 0.8), rough, worn),
                      geometry_normal=g.bumped("grained", normals, grain, g.times("grain_part", "float", worn, grained)),
                      coat_weight=waxed, coat_ior=1.5, coat_roughness=0.2, coat_darkening=0.3,
                      geometry_coat_normal=g.bumped("beaded", normals, bead, g.times("bead_part", "float", worn, beads)), **glow_of(g, look))


def cloth(look, woven=0.9, fuzz=0.35, soaked=0.85):
    """Woven cloth with the soft edge its fibers give it against a light, darker and shinier where the rain
    has soaked it. Skin in the same picture stays as it is."""
    g = Graph()
    color, rough, metal, normals = pictures_of(g, look)
    weave = g.picture("weave", "vector3", "weave.png", tiles=look["tiles"])
    worn = g.node("extract", "worn", "float", in_=g.picture("parts", "color3", look["parts"]), index=Index(0))
    ran = g.node("extract", "ran", "float", in_=g.picture("streaks", "color3", "rain_streaks.jpg", tiles=look["tiles"] * 0.12), index=Index(0))
    wet = g.times("wet", "float", worn, g.node("smoothstep", "ran_down", "float", in_=ran, low=0.05, high=1.0 / soaked - 0.5))
    return g.document(base_color=g.mix("soaked", "color3", g.times("dark", "color3", color, 0.62), color, wet), base_metalness=metal, base_diffuse_roughness=0.7,
                      specular_roughness=g.mix("shine", "float", 0.52, rough, wet), specular_weight=g.mix("shown", "float", 0.8, 0.6, wet),
                      geometry_normal=g.bumped("threads", normals, weave, g.times("woven", "float", worn, woven)), fuzz_weight=g.times("fuzz", "float", worn, fuzz), fuzz_roughness=0.45,
                      fuzz_color=g.mix("fiber", "color3", color, g.node("constant", "pale", "color3", value=Color((0.5, 0.5, 0.5))), 0.5), **glow_of(g, look))


def skin(look, wet=0.35):
    """Skin under a film of rain. Light soaks into it and comes out up to millimeters away, red the
    farthest, so it goes on past the edge of a shadow and through an ear. Hair, which is darker, stays as it is."""
    g = Graph()
    color, rough, metal, normals = pictures_of(g, look)
    bead = g.picture("bead", "vector3", "beads.png", tiles=look["tiles"])
    red = g.node("extract", "red", "float", in_=color, index=Index(0))
    bare = g.node("smoothstep", "bare", "float", in_=red, low=0.08, high=0.25)
    return g.document(base_color=color, base_metalness=metal, specular_roughness=rough, subsurface_weight=bare, subsurface_color=color,
                      # In meters, as the street is.
                      subsurface_radius=0.0035, subsurface_radius_scale=Color((1.0, 0.37, 0.19)),
                      geometry_normal=g.node("normalmap", "way", "vector3", in_=normals), coat_weight=g.times("film", "float", bare, wet), coat_roughness=0.15, coat_darkening=0.0,
                      geometry_coat_normal=g.bumped("beaded", normals, bead, g.times("bead_part", "float", bare, 0.4)), **glow_of(g, look))


def worn_metal(look, scratches=0.35):
    """Bare metal, brushed and handled: streaks and prints change how it shines from place to place."""
    g = Graph()
    color, rough, metal, normals = pictures_of(g, look)
    wear = g.node("extract", "wear", "float", in_=g.picture("handled", "color3", "handled.jpg", tiles=look["tiles"]), index=Index(0))
    uneven = g.node("add", "uneven", "float", in1=rough, in2=g.times("wear_part", "float", g.node("subtract", "wear_off", "float", in1=wear, in2=0.5), scratches))
    return g.document(base_color=color, base_metalness=metal, specular_roughness=g.node("clamp", "shine", "float", in_=uneven, low=0.06, high=1.0),
                      geometry_normal=g.node("normalmap", "way", "vector3", in_=normals), **glow_of(g, look))


def rubber(look, treaded=0.9):
    """A tire: black rubber with grooves cut across it, and water left in streaks. The metal of the rim in
    the same picture stays as it is."""
    g = Graph()
    color, rough, metal, normals = pictures_of(g, look)
    tire = g.node("subtract", "tire", "float", in1=1.0, in2=metal)
    ran = g.node("extract", "ran", "float", in_=g.picture("streaks", "color3", "rain_streaks.jpg", tiles=(3.0, 9.0)), index=Index(0))
    wet = g.times("wet", "float", tire, ran)
    tread = g.picture("tread", "vector3", "tread.png", tiles=look["tiles"])
    return g.document(base_color=g.mix("black", "color3", g.times("dark", "color3", color, 0.3), color, tire), base_metalness=metal, base_diffuse_roughness=0.4,
                      specular_roughness=g.mix("slick", "float", 0.36, g.mix("worn", "float", 0.62, rough, tire), wet),
                      geometry_normal=g.bumped("grooved", normals, tread, g.times("tread_part", "float", tire, treaded)))


def glass_tube(look):
    """A lit tube: hotter along its middle than at its edges, in clear glass."""
    g = Graph()
    facing = g.node("facingratio", "facing", "float")
    core = g.node("smoothstep", "core", "float", in_=facing, low=0.7, high=1.0)
    glow = g.node("constant", "glow", "color3", value=Color(look["glow"]))
    peak = max(look["glow"])
    hot = g.node("constant", "hot", "color3", value=Color(tuple(v + 0.12 * peak for v in look["glow"])))
    return g.document(base_color=Color((0.02, 0.02, 0.02)), specular_roughness=0.05, emission_luminance=1.0, emission_color=g.mix("lit", "color3", hot, glow, core))


# --------------------------------------------------------------------------- the pictures that tile


def tiling_pictures(folder: Path):
    """Draws the small pictures the kinds tile over a surface, each once."""
    wanted = ("white.png", "flat.png", "asphalt_grain.jpg", "flakes.png", "beads.png", "leather_grain.png", "weave.png", "handled.jpg", "rain_streaks.jpg", "tread.png")
    if all((folder / name).exists() for name in wanted):
        return
    import numpy as np
    from PIL import Image

    rng = np.random.default_rng(17)
    size = 512

    def clouds(cells, octaves=4):
        """Noise that tiles, from 0 to 1."""
        held = np.zeros((size, size))
        for octave in range(octaves):
            wave = np.fft.fft2(rng.normal(size=(size, size)))
            far = np.hypot(np.fft.fftfreq(size)[:, None], np.fft.fftfreq(size)[None]) * size
            at = cells * 2**octave
            part = np.fft.ifft2(wave * np.exp(-(((far - at) / (0.5 * at)) ** 2))).real
            held += part / part.std() * 0.5**octave
        return np.clip(held / held.std() * 0.2 + 0.5, 0, 1)

    def nearest(count):
        """How far each texel is from the nearest and the next of `count` points, in texels, tiling."""
        points = rng.random((count, 2)) * size
        y, x = np.mgrid[:size, :size]
        first, second, which = np.full((size, size), 1e9), np.full((size, size), 1e9), np.zeros((size, size), int)
        for number, (py, px) in enumerate(points):
            dy, dx = (np.abs(x - py) for x, py in ((y, py), (x, px)))
            far = np.hypot(np.minimum(dy, size - dy), np.minimum(dx, size - dx))
            second = np.where(far < first, first, np.minimum(second, far))
            which = np.where(far < first, number, which)
            first = np.minimum(first, far)
        return first, second, which

    def normals(height, steep):
        right = (np.roll(height, -1, 1) - np.roll(height, 1, 1)) * steep
        down = (np.roll(height, -1, 0) - np.roll(height, 1, 0)) * steep
        way = np.stack([-right, down, np.ones_like(height)], -1)
        return way / np.linalg.norm(way, axis=-1, keepdims=True) * 0.5 + 0.5

    def save(name, held):
        Image.fromarray(np.uint8(np.clip(held, 0, 1) * 255 + 0.5)).save(folder / name, **({"quality": 90} if name.endswith("jpg") else {"optimize": True}))

    save("white.png", np.ones((4, 4, 3)))
    save("flat.png", np.broadcast_to((0.5, 0.5, 1.0), (4, 4, 3)))
    # Stones pressed into tar: domes of many sizes with the tar lower between them.
    first, second, which = nearest(1500)
    stones = np.clip((second - first) / 6.0, 0, 1) ** 0.6 * (0.55 + 0.45 * rng.random(1500)[which])
    save("asphalt_grain.jpg", normals(stones + 0.25 * clouds(60, 2), 1.6))
    # Flakes of metal in paint, each a facet leaning its own way.
    _, _, which = nearest(3000)
    lean = rng.normal(scale=0.5, size=(3000, 2))[which]
    way = np.concatenate([lean, np.ones((size, size, 1))], -1)
    save("flakes.png", way / np.linalg.norm(way, axis=-1, keepdims=True) * 0.5 + 0.5)
    # Beads of rain: caps of water of a few sizes, standing apart.
    height = np.zeros((size, size))
    y, x = np.mgrid[:size, :size]
    for radius, count in ((15, 26), (9, 90), (5, 260), (3, 420)):
        for py, px in rng.random((count, 2)) * size:
            dy, dx = np.abs(y - py), np.abs(x - px)
            far = np.hypot(np.minimum(dy, size - dy), np.minimum(dx, size - dx) * rng.uniform(0.85, 1.15))
            cap = np.sqrt(np.clip(1 - (far / radius) ** 2, 0, 1)) * radius * 0.55
            height = np.where((cap > 0) & (height == 0), cap, height)
    save("beads.png", normals(height, 0.5))
    # Leather: small plates with creases between them, over longer folds.
    first, second, _ = nearest(1100)
    plates = np.clip((second - first) / 5.0, 0, 1) ** 0.5
    save("leather_grain.png", normals(plates * 1.3 + 2.0 * clouds(9, 3), 0.8))
    # Two sets of threads that go over and under each other.
    threads = 64
    a, b = x * threads / size, y * threads / size
    over = (np.floor(a) + np.floor(b)) % 2
    round_a, round_b = np.sin(np.pi * (a % 1)), np.sin(np.pi * (b % 1))
    save("weave.png", normals(np.where(over > 0, round_a * (0.6 + 0.4 * round_b), round_b * (0.6 + 0.4 * round_a)) * 2.0, 0.6))
    # Brushed streaks, and the prints and stains of use.
    streaks = np.repeat(rng.random((size, 1)), size, 1) * 0.35 + 0.65 * clouds(5, 5)
    save("handled.jpg", np.repeat(streaks[..., None], 3, -1))
    # Rain that has run down a wall: narrow streaks of many lengths under a wetter band.
    runs = np.zeros((size, size))
    for px, py, long, wide in zip(rng.random(170) * size, rng.random(170) * size, rng.uniform(60, 420, 170), rng.uniform(2, 11, 170)):
        dx = np.abs(x - px)
        along = np.mod(y - py, size) / long
        runs = np.maximum(runs, np.exp(-((np.minimum(dx, size - dx) / wide) ** 2)) * np.clip(1 - along, 0, 1) ** 0.7)
    save("rain_streaks.jpg", np.repeat(np.clip(runs * (0.6 + 0.8 * clouds(7)) + 0.35 * (clouds(3) - 0.5), 0, 1)[..., None], 3, -1))
    # A tire's tread: grooves that lean out from its middle, narrower towards its sides, and the rubber's grain.
    u, v = x / size, y / size
    lean = np.abs((u * 2 + 0.9 * np.abs(v - 0.5) * 2) % 1 - 0.5)
    groove = np.clip((lean - 0.10 * np.sin(np.pi * v)) / 0.03, 0, 1) * 6
    save("tread.png", normals(groove + 0.5 * clouds(70, 2), 0.8))


def clothed_parts(folder: Path, name: str, color: str):
    """White where the picture `color` shows neither skin nor hair: the clothes."""
    if (folder / name).exists():
        return
    import numpy as np
    from PIL import Image, ImageFilter

    held = np.asarray(Image.open(folder / color).convert("RGB"), "f4") / 255
    skin = np.clip((held[..., 0] - held[..., 2] - 0.06) / 0.06, 0, 1)
    grown = Image.fromarray(np.uint8(skin * 255)).filter(ImageFilter.MaxFilter(9)).filter(ImageFilter.GaussianBlur(3))
    Image.fromarray(255 - np.asarray(grown)).convert("RGB").save(folder / name, quality=88)


# ------------------------------------------------------------------------------- which look is what

#: The looks each kind draws, and how often its tiling pictures repeat over the look's own. The first
#: group whose names match a look takes it. `Tower`, `ScreenWall`, `SignTicker` and `SignGirder` show live
#: pictures wired into their Preview Surface, and stay as they are.
KINDS = (
    ("RoadNear", wet_ground, dict(tiles=(24.0, 48.0))),
    ("RoadMiddle", wet_ground, dict(tiles=(24.0, 80.0))),
    ("RoadFar", wet_ground, dict(tiles=(24.0, 104.0))),
    ("Pavement", wet_ground, dict(tiles=(14.0, 32.0), damp=0.6, stones=0.35)),
    ("Bike6|Bike7|SportsCar|Taxi|Sedan|BikePaint|BridgePaint|Vending[0-9]", coated_paint, dict(tiles=5.0)),
    ("Umbrella(Black|Teal|Red)|Flyer|CarGlass|RunnerMask|Tarp|ConeOrange|Cabinet|Enamel", coated_paint, dict(tiles=4.0, flakes=0.0, beads=0.7)),
    ("Concrete|(Blue|Red)?Plaster|(Dark)?Brick|Cracked|Facade|Tiled|Peeling|Tiles|Posters", rained_wall, dict(tiles=1.0)),
    ("Window[A-Z].*|Sign(?!Ticker|Girder).*|Screens", lit_glass, dict(tiles=2.0)),
    ("StreetwearRed|RunnerJacket.*|Suit(Pink|Boots)?", leather, dict(tiles=9.0)),
    ("Streetwear|StreetwearRider|StreetwearSand|StreetwearTeal|RunnerLegs|Cloth[0-9]|Curtain.*|Awning[0-9]", cloth, dict(tiles=10.0)),
    ("(Runner|Suit)Head", skin, dict(tiles=6.0)),
    ("Bike8|Bike1[12]|Metal|ChromeEdge|Tin|Iron|Shutter[0-9]|TaxiWheels|SedanWheels|SuitGadgets", worn_metal, dict(tiles=3.0)),
    ("Bike9|Bike10|Rubber", rubber, dict(tiles=(22.0, 5.0))),
    ("Neon.*|Edge(Cyan|Pink|Amber|Violet)|TowerEdge", glass_tube, {}),
)
#: The cars whose own picture says their paint is bare metal all over, which at night is as dark as the
#: street it mirrors, and how much of one their paint is.
PAINTED = {"Taxi": 0.12, "Flyer": 0.12}


def the_kind_of(name):
    return next(((kind, dict(given)) for names, kind, given in KINDS if re.fullmatch(names, name)), None)


def what_it_has(preview):
    """The pictures and numbers of a look's Preview Surface."""

    def fed(name):
        given = preview.GetInput(name)
        sources = given.GetConnectedSources()[0] if given else []
        if not sources:
            return None, None, given.Get() if given else None
        texture = type(preview)(sources[0].source.GetPrim())
        scale = texture.GetInput("scale")
        return Path(texture.GetInput("file").Get().path).name, sources[0].sourceName, scale.Get() if scale else None

    color, _, tint = fed("diffuseColor")
    rough, channel, number = fed("roughness")
    metal, metal_channel, metal_number = fed("metallic")
    of = lambda file, channel, number: tuple(float(c == channel) for c in "rgb") if file else (float(number or 0.0), 0.0, 0.0)
    glow, _, light = fed("emissiveColor")
    return dict(color=color, tint=tuple(tint)[:3] if tint is not None else (1.0, 1.0, 1.0), rough=rough or metal, rough_of=of(rough, channel, number),
                metal_of=of(metal, metal_channel, metal_number), normal=fed("normal")[0], glow=None if glow or light is None else tuple(light),
                glows=glow, glows_tint=tuple(light)[:3] if glow and light is not None else (1.0,) * 3 if glow else (0.0,) * 3)


def dressed(stage, beside: str):
    """Gives each look of `stage` that one of `KINDS` draws its document, `beside` being the way from the
    stage's file to this folder. Returns the looks dressed."""
    from pxr import Sdf, UsdShade

    done = []
    for prim in [p for p in stage.Traverse() if p.IsA(UsdShade.Material)]:
        name, kind = prim.GetName(), the_kind_of(prim.GetName())
        look = UsdShade.Material(prim)
        preview = look.ComputeSurfaceSource()[0]
        if kind is None or not preview:
            continue
        kind, given = kind
        if name in PAINTED:
            preview.GetInput("metallic").ClearSources()
            preview.GetInput("metallic").Set(PAINTED[name])
        held = what_it_has(preview)
        # Of what glows evenly, only the tubes are drawn here, and the kinds of matte ground hold no picture's glow.
        if (kind is glass_tube) != bool(held["glow"]) or held["glows"] and kind in (wet_ground, rained_wall):
            continue
        held.update(tiles=given.pop("tiles", 1.0), dye=Color((0.8, 0.8, 0.8)), parts="white.png")
        if kind in (leather, cloth) and name.startswith(("Streetwear", "Runner")):
            # Told by the picture as it was before its cloth was dyed, for a warm dye looks like skin.
            undyed = re.sub("(Rider|Red|Sand|Teal|Yellow)$", "", name)
            held["parts"] = f"{undyed}_parts.jpg"
            clothed_parts(HERE / "textures", held["parts"], f"{undyed}_color.jpg")
        (HERE / "materials").mkdir(exist_ok=True)
        (HERE / "materials" / f"{name}.mtlx").write_text(kind(held, **given))
        shader = UsdShade.Shader.Define(stage, prim.GetPath().AppendChild("MaterialX"))
        of = shader.GetPrim()
        of.CreateAttribute("info:implementationSource", Sdf.ValueTypeNames.Token, False, Sdf.VariabilityUniform).Set("sourceAsset")
        of.CreateAttribute("info:mtlx:sourceAsset", Sdf.ValueTypeNames.Asset, False, Sdf.VariabilityUniform).Set(f"{beside}materials/{name}.mtlx")
        of.CreateAttribute("info:mtlx:sourceAsset:subIdentifier", Sdf.ValueTypeNames.Token, False, Sdf.VariabilityUniform).Set("look")
        look.CreateSurfaceOutput("mtlx").ConnectToSource(shader.CreateOutput("surface", Sdf.ValueTypeNames.Token))
        if kind in (coated_paint, lit_glass):
            # The reflections are traced as smooth as the Preview Surface's clear coat.
            preview.CreateInput("clearcoat", Sdf.ValueTypeNames.Float).Set(1.0)
            preview.CreateInput("clearcoatRoughness", Sdf.ValueTypeNames.Float).Set(0.03)
        done.append(name)
    return done


def dress_the_street():
    from pxr import Usd

    tiling_pictures(HERE / "textures")
    done = set()
    for file, beside in [(HERE / "neon_street.usda", "./"), *((f, "../../") for f in sorted((HERE / "props" / "made").glob("*.usdc")))]:
        stage = Usd.Stage.Open(str(file), Usd.Stage.LoadNone)
        done.update(dressed(stage, beside))
        stage.GetRootLayer().Save()
    print(f"{len(done)} looks: {', '.join(sorted(done))}")


if __name__ == "__main__":
    dress_the_street()
