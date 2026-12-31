# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Builds `neon_alley.usda`, its props and its textures from Poly Haven's models and materials.

    python build_alley.py DOWNLOADED

`DOWNLOADED` holds each model as `p/NAME/NAME.gltf` and each material's pictures as `t/NAME_Diffuse.jpg`,
`_nor_gl.jpg` and `_Rough.jpg`, from https://polyhaven.com (CREDITS.md names them). It needs `usd-core`,
`numpy` and `Pillow`, and the IPA Gothic and Inter fonts for the signs' words. Meters, Y up; the alley
runs along -Z between two walls, its road at Y 0."""

from __future__ import annotations

import itertools
import json
import math
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont
from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux, UsdShade, Vt

HERE = Path(__file__).resolve().parent
JAPANESE = "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf"
LATIN = "/usr/share/fonts/opentype/inter/Inter-Black.otf"

#: The walls' faces, the near end behind the camera and the far end of the alley.
LEFT, RIGHT, NEAR, FAR = -2.4, 2.4, 9.0, -27.0
CURB = 1.65
CURB_HEIGHT = 0.11

# --------------------------------------------------------------------------- props

_TYPES = {5126: "<f4", 5125: "<u4", 5123: "<u2", 5121: "u1"}
_WIDTHS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}


def recompressed(downloaded: Path, to: Path):
    """The picture at `downloaded` written `to` a smaller file."""
    Image.open(downloaded).convert("RGB").save(to, quality=82)


def turned(q, v):
    """`v` turned by the quaternion `q`, x y z w."""
    axis, w = np.array(q[:3]), q[3]
    t = 2.0 * np.cross(axis, v)
    return v + w * t + np.cross(axis, t)


class Prop:
    """The parts of a downloaded model, written once as a file the alley places many times."""

    def __init__(self, downloads: Path, name: str, parts: dict[str, list[str]], scale: float = 1.0):
        self.name, folder = name, downloads / "p" / name
        gltf = json.loads((folder / f"{name}.gltf").read_text())
        data = [(folder / b["uri"]).read_bytes() for b in gltf["buffers"]]
        nodes = {n["name"]: n for n in gltf["nodes"]}

        def read(index: int) -> np.ndarray:
            a = gltf["accessors"][index]
            view = gltf["bufferViews"][a["bufferView"]]
            kind, across = np.dtype(_TYPES[a["componentType"]]), _WIDTHS[a["type"]]
            start = view.get("byteOffset", 0) + a.get("byteOffset", 0)
            step = view.get("byteStride", 0) or kind.itemsize * across
            raw = np.frombuffer(data[view["buffer"]], np.uint8, count=(a["count"] - 1) * step + kind.itemsize * across, offset=start)
            rows = np.lib.stride_tricks.as_strided(raw, (a["count"], kind.itemsize * across), (step, 1))
            return np.frombuffer(rows.tobytes(), kind).reshape(a["count"], across)

        into = HERE / "props" / name
        (into / "textures").mkdir(parents=True, exist_ok=True)
        for part, names in parts.items():
            stage = Usd.Stage.CreateNew(str(into / f"{part}.usdc"))
            UsdGeom.SetStageUpAxis(stage, "Y")
            UsdGeom.SetStageMetersPerUnit(stage, 1.0)
            root = UsdGeom.Xform.Define(stage, "/Prop")
            stage.SetDefaultPrim(root.GetPrim())
            UsdGeom.Scope.Define(stage, "/Prop/Looks")
            by_material: dict[int, list] = {}
            first = nodes[names[0]].get("translation", [0, 0, 0])
            for each in names:
                node = nodes[each]
                for primitive in gltf["meshes"][node["mesh"]]["primitives"]:
                    at = primitive["attributes"]
                    points = read(at["POSITION"]).astype("f8") * np.array(node.get("scale", [1, 1, 1]))
                    normals = read(at["NORMAL"]).astype("f8")
                    if "rotation" in node:
                        points, normals = turned(node["rotation"], points), turned(node["rotation"], normals)
                    points += np.array(node.get("translation", [0, 0, 0])) - np.array(first)
                    st = read(at["TEXCOORD_0"]).astype("f8")
                    st = np.stack([st[:, 0], 1.0 - st[:, 1]], 1)
                    by_material.setdefault(primitive["material"], []).append((points * scale, normals, st, read(primitive["indices"])[:, 0]))
            for number, (material, pieces) in enumerate(by_material.items()):
                offsets = np.cumsum([0] + [len(p[0]) for p in pieces])
                mesh(stage, f"/Prop/Mesh{number}", np.concatenate([p[0] for p in pieces]),
                     np.concatenate([p[3].astype("i8") + o for p, o in zip(pieces, offsets)]).reshape(-1, 3),
                     np.concatenate([p[2] for p in pieces]), f"/Prop/Looks/Material{number}",
                     np.concatenate([p[1] for p in pieces]))
                self._material(stage, gltf, gltf["materials"][material], folder, into, f"/Prop/Looks/Material{number}")
            stage.GetRootLayer().Save()

    @staticmethod
    def _material(stage, gltf, held, folder, into, path):
        rough = held.get("pbrMetallicRoughness", {})

        def picture(slot):
            if slot is None:
                return None
            uri = gltf["images"][gltf["textures"][slot["index"]]["source"]]["uri"]
            uri = str(Path(uri).with_suffix(".jpg"))
            if not (into / uri).exists():
                recompressed(folder / gltf["images"][gltf["textures"][slot["index"]]["source"]]["uri"], into / uri)
            return f"./{uri}"

        both = picture(rough.get("metallicRoughnessTexture"))
        material(stage, path, picture(rough.get("baseColorTexture")) or rough.get("baseColorFactor", [0.5] * 3)[:3],
                 roughness=both and (both, "g") or rough.get("roughnessFactor", 0.5),
                 metallic=both and (both, "b") or rough.get("metallicFactor", 0.0),
                 normal=picture(held.get("normalTexture")))


# --------------------------------------------------------------------------- what a scene is made of


def mesh(stage, path, points, faces, st, look, normals=None, double_sided=True):
    """Triangles or quads with their places on their look's pictures, `faces` as rows of points."""
    it = UsdGeom.Mesh.Define(stage, path)
    it.CreateSubdivisionSchemeAttr("none")
    it.CreateDoubleSidedAttr(double_sided)
    it.CreatePointsAttr(Vt.Vec3fArray.FromNumpy(np.asarray(points, "f4")))
    faces = np.asarray(faces, "i4")
    it.CreateFaceVertexCountsAttr(Vt.IntArray.FromNumpy(np.full(len(faces), faces.shape[1], "i4")))
    it.CreateFaceVertexIndicesAttr(Vt.IntArray.FromNumpy(faces.reshape(-1)))
    if normals is not None:
        it.CreateNormalsAttr(Vt.Vec3fArray.FromNumpy(np.asarray(normals, "f4")))
        it.SetNormalsInterpolation("vertex")
    held = UsdGeom.PrimvarsAPI(it).CreatePrimvar("st", Sdf.ValueTypeNames.TexCoord2fArray, "vertex")
    held.Set(Vt.Vec2fArray.FromNumpy(np.asarray(st, "f4")))
    points = np.asarray(points)
    it.CreateExtentAttr(Vt.Vec3fArray([Gf.Vec3f(*map(float, points.min(0))), Gf.Vec3f(*map(float, points.max(0)))]))
    UsdShade.MaterialBindingAPI.Apply(it.GetPrim()).GetPrim().CreateRelationship("material:binding").SetTargets([look])
    return it


def material(stage, path, color, roughness=0.5, metallic=0.0, normal=None, emissive=None, glow=1.0, ior=1.5, opacity=1.0, tint=1.0):
    """A `UsdPreviewSurface`: each of its inputs a value, a picture's path or, for one number, a picture's
    path and channel. `glow` is how bright an `emissive` picture's white is."""
    it = UsdShade.Material.Define(stage, path)
    surface = UsdShade.Shader.Define(stage, f"{path}/PreviewSurface")
    surface.CreateIdAttr("UsdPreviewSurface")
    it.CreateSurfaceOutput().ConnectToSource(surface.ConnectableAPI(), "surface")
    reader = UsdShade.Shader.Define(stage, f"{path}/StReader")
    reader.CreateIdAttr("UsdPrimvarReader_float2")
    reader.CreateInput("varname", Sdf.ValueTypeNames.String).Set("st")

    def feed(name, kind, value, channel="rgb", srgb=False, scale=None, bias=None):
        given = surface.CreateInput(name, kind)
        if not isinstance(value, str):
            given.Set(Gf.Vec3f(*map(float, value)) if isinstance(value, (tuple, list)) else value)
            return
        texture = UsdShade.Shader.Define(stage, f"{path}/{name}_texture")
        texture.CreateIdAttr("UsdUVTexture")
        texture.CreateInput("file", Sdf.ValueTypeNames.Asset).Set(value)
        texture.CreateInput("st", Sdf.ValueTypeNames.Float2).ConnectToSource(reader.ConnectableAPI(), "result")
        texture.CreateInput("sourceColorSpace", Sdf.ValueTypeNames.Token).Set("sRGB" if srgb else "raw")
        for side in ("wrapS", "wrapT"):
            texture.CreateInput(side, Sdf.ValueTypeNames.Token).Set("repeat")
        if scale is not None:
            texture.CreateInput("scale", Sdf.ValueTypeNames.Float4).Set(Gf.Vec4f(*scale))
        if bias is not None:
            texture.CreateInput("bias", Sdf.ValueTypeNames.Float4).Set(Gf.Vec4f(*bias))
        given.ConnectToSource(texture.ConnectableAPI(), channel)

    number, three = Sdf.ValueTypeNames.Float, Sdf.ValueTypeNames.Color3f
    feed("diffuseColor", three, color, srgb=True, scale=(tint, tint, tint, 1.0) if isinstance(color, str) and tint != 1.0 else None)
    for name, value in (("roughness", roughness), ("metallic", metallic)):
        feed(name, number, *(value if isinstance(value, tuple) else (value, "r")))
    if normal:
        feed("normal", Sdf.ValueTypeNames.Normal3f, normal, scale=(2, 2, 2, 1), bias=(-1, -1, -1, 0))
    if emissive is not None:
        feed("emissiveColor", three, emissive, srgb=True, scale=(glow, glow, glow, 1.0) if isinstance(emissive, str) else None)
    surface.CreateInput("ior", number).Set(ior)
    if opacity < 1.0:
        surface.CreateInput("opacity", number).Set(opacity)
    return it


class Pieces:
    """Boxes and faces that share one look, gathered into one mesh, their pictures laid on by the meter."""

    def __init__(self, per_picture: float = 1.0):
        self.points, self.faces, self.st, self.size = [], [], [], per_picture

    def face(self, a, b, c, d, st=None):
        a, b, c, d = (np.asarray(each, "f8") for each in (a, b, c, d))
        start = len(self.points)
        self.points += [a, b, c, d]
        self.faces.append([start, start + 1, start + 2, start + 3])
        if st is None:
            n = np.abs(np.cross(b - a, d - a))
            axes = [(2, 1), (0, 2), (0, 1)][int(np.argmax(n))]
            st = [(p[axes[0]] / self.size, p[axes[1]] / self.size) for p in (a, b, c, d)]
        self.st += st

    def box(self, low, high):
        (x0, y0, z0), (x1, y1, z1) = low, high
        for q in (((x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)), ((x1, y0, z0), (x0, y0, z0), (x0, y1, z0), (x1, y1, z0)),
                  ((x1, y0, z1), (x1, y0, z0), (x1, y1, z0), (x1, y1, z1)), ((x0, y0, z0), (x0, y0, z1), (x0, y1, z1), (x0, y1, z0)),
                  ((x0, y1, z1), (x1, y1, z1), (x1, y1, z0), (x0, y1, z0)), ((x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1))):
            self.face(*q)

    def tube(self, line, radius, sides=6):
        """A round tube along the points of `line`."""
        line = np.asarray(line, "f8")
        ways = np.gradient(line, axis=0)
        ways /= np.linalg.norm(ways, axis=1, keepdims=True)
        up = np.array([0.0, 0.0, 1.0]) if abs(ways[0][2]) < 0.9 else np.array([0.0, 1.0, 0.0])
        rings = []
        for at, way in zip(line, ways):
            across = np.cross(way, up)
            across /= np.linalg.norm(across)
            up = np.cross(across, way)
            rings.append([at + radius * (math.cos(t) * across + math.sin(t) * up) for t in np.linspace(0, 2 * math.pi, sides, endpoint=False)])
        start = len(self.points)
        self.points += [p for ring in rings for p in ring]
        self.st += [(i / 4, j / sides) for i in range(len(rings)) for j in range(sides)]
        for i in range(len(rings) - 1):
            for j in range(sides):
                k = (j + 1) % sides
                self.faces.append([start + i * sides + j, start + i * sides + k, start + (i + 1) * sides + k, start + (i + 1) * sides + j])

    def write(self, stage, path, look):
        if self.faces:
            mesh(stage, path, self.points, self.faces, self.st, look)


# --------------------------------------------------------------------------- pictures


def noise(shape, cells, seed, octaves=5):
    """Smooth noise from 0 to 1, `cells` across the shorter side at its coarsest."""
    rng, out, total = np.random.default_rng(seed), np.zeros(shape, "f4"), 0.0
    short = min(shape)
    for octave in range(octaves):
        n = cells * 2 ** octave
        small = rng.random((max(2, round(n * shape[0] / short) + 1), max(2, round(n * shape[1] / short) + 1))).astype("f4")
        share = 0.5 ** octave
        out += share * np.asarray(Image.fromarray(small).resize((shape[1], shape[0]), Image.BICUBIC))
        total += share
    return out / total


def smooth(low, high, value):
    t = np.clip((value - low) / (high - low), 0, 1)
    return t * t * (3 - 2 * t)


def tiled(path: Path, shape, rows_per_picture: float, gray=False):
    """The picture at `path` repeated over `shape`, each repeat `rows_per_picture` rows high."""
    picture = Image.open(path).convert("L" if gray else "RGB")
    side = max(1, round(rows_per_picture))
    held = np.asarray(picture.resize((side, side), Image.LANCZOS), "f4") / 255
    reps = (-(-shape[0] // side), -(-shape[1] // side)) + (() if gray else (1,))
    return np.tile(held, reps)[: shape[0], : shape[1]]


def save(name: str, held, quality=88):
    held = np.clip(np.asarray(held) * 255 + 0.5, 0, 255).astype("u1")
    (HERE / "textures").mkdir(exist_ok=True)
    Image.fromarray(held).save(HERE / "textures" / name, quality=quality)
    return f"./textures/{name}"


def wet_ground(downloads: Path, name: str, source: str, wide: float, long: float, per_meter: int, picture_meters: float, wetness: float, seed: int):
    """The pictures of rained-on ground `wide` by `long` meters: water stands in the low places, still and
    dark, and the rest is damp. Rows run away from the camera."""
    shape = (round(long * per_meter), round(wide * per_meter))
    color = tiled(downloads / "t" / f"{source}_Diffuse.jpg", shape, picture_meters * per_meter)
    rough = tiled(downloads / "t" / f"{source}_Rough.jpg", shape, picture_meters * per_meter, gray=True)
    normal = tiled(downloads / "t" / f"{source}_nor_gl.jpg", shape, picture_meters * per_meter)
    low = noise(shape, 2.2, seed, 6)
    low = (low - low.mean()) / low.std()
    # Loose stones and the asphalt's own grain break up the water's edge.
    grain = color.mean(2) - np.asarray(Image.fromarray(np.uint8(color.mean(2) * 255)).filter(ImageFilter.GaussianBlur(per_meter * 0.05)), "f4") / 255
    height = low - 2.2 * grain
    level = float(np.quantile(height, wetness))
    water = smooth(level + 0.16, level - 0.10, height)[..., None]
    damp = smooth(level + 1.5, level + 0.1, height)[..., None]
    lit = color ** 2.2
    lit *= 0.62 - 0.27 * damp
    lit = lit * (1 - 0.72 * water)
    roughness = np.clip(rough * (0.72 - 0.34 * damp[..., 0]), 0.16, 1.0) * (1 - water[..., 0]) + 0.025 * water[..., 0]
    flat = np.array([0.5, 0.5, 1.0], "f4")
    normal = normal * (1 - 0.35 * damp) + flat * 0.35 * damp
    normal = normal * (1 - water) + flat * water
    return (save(f"{name}_color.jpg", lit ** (1 / 2.2)), save(f"{name}_roughness.jpg", roughness), save(f"{name}_normal.jpg", normal, 90))


def font(path, size):
    return ImageFont.truetype(path, size)


def words(draw, box, text, color, face=None, upright=False):
    """`text` as large as `box` holds it, its letters one below the other where `upright`."""
    x0, y0, x1, y1 = box
    face = face or (LATIN if text.isascii() else JAPANESE)
    lines = list(text) if upright else [text]
    each = (y1 - y0) / len(lines)
    size = int(each * (0.96 if upright else 1.0))
    while size > 6:
        held = font(face, size)
        if all(draw.textbbox((0, 0), line, font=held, stroke_width=size // 40)[2] <= x1 - x0 for line in lines):
            break
        size -= 2
    for i, line in enumerate(lines):
        draw.text(((x0 + x1) / 2, y0 + each * (i + 0.5)), line, font=font(face, size), fill=color, anchor="mm", stroke_width=size // 40, stroke_fill=color)


def sign_picture(name, size, back, parts, border=None, tubes=0.25):
    """A lit sign's face: `parts` are a box from 0 to 1, words, their color and whether they stand upright.
    `tubes` is how much the lamps behind the face show."""
    w, h = size
    face = Image.new("RGB", size, back)
    draw = ImageDraw.Draw(face)
    if border:
        for i in range(3):
            draw.rounded_rectangle([14 + i, 14 + i, w - 15 - i, h - 15 - i], 18, outline=border, width=5)
    for (x0, y0, x1, y1), text, color, upright in parts:
        words(draw, (x0 * w, y0 * h, x1 * w, y1 * h), text, color, upright=upright)
    held = np.asarray(face, "f4") / 255
    rows = np.linspace(0, 1, h)[:, None, None]
    lamps = 1 - tubes * (0.5 + 0.5 * np.cos(rows * math.pi * 2 * max(2, round(h / 220))))
    dirt = 1 - 0.22 * smooth(0.5, 0.75, noise((h, w), 4, sum(name.encode())))[..., None]
    return save(f"{name}.jpg", held * lamps * dirt, 90)


# --------------------------------------------------------------------------- the alley


class Alley:
    def __init__(self, downloads: Path):
        self.downloads = downloads
        self.stage = Usd.Stage.CreateInMemory()
        UsdGeom.SetStageUpAxis(self.stage, "Y")
        UsdGeom.SetStageMetersPerUnit(self.stage, 1.0)
        root = UsdGeom.Xform.Define(self.stage, "/Alley")
        self.stage.SetDefaultPrim(root.GetPrim())
        UsdGeom.Scope.Define(self.stage, "/Alley/Looks")
        for group in ("Ground", "Built", "Signs", "Neon", "Lanterns", "Props", "Lights"):
            UsdGeom.Xform.Define(self.stage, f"/Alley/{group}")
        self.stage.SetMetadata("documentation", "A narrow alley at night after rain, lit by its signs, for Tatolab's neon-alley example.")
        self.counts: dict[str, int] = {}
        self.pieces: dict[str, Pieces] = {}

    def number(self, name):
        self.counts[name] = self.counts.get(name, -1) + 1
        return f"{name}{self.counts[name]}"

    def look(self, name, *args, **kw):
        material(self.stage, f"/Alley/Looks/{name}", *args, **kw)

    def of(self, look, per_picture=1.0) -> Pieces:
        return self.pieces.setdefault(look, Pieces(per_picture))

    def downloaded_look(self, name, source, size, tint=1.0, rough=None):
        """A material as it was scanned, its pictures copied beside the scene, `size` meters to a picture."""
        paths = []
        for kind in ("Diffuse", "Rough", "nor_gl"):
            to = HERE / "textures" / f"{source}_{kind}.jpg"
            to.parent.mkdir(exist_ok=True)
            recompressed(self.downloads / "t" / f"{source}_{kind}.jpg", to)
            paths.append(f"./textures/{to.name}")
        self.look(name, paths[0], roughness=(paths[1], "r") if rough is None else rough, normal=paths[2], tint=tint)
        self.of(name, size)

    def prop(self, name, part, at, turn=0.0, scale=1.0, tilt=(0.0, 0.0)):
        path = f"/Alley/Props/{self.number(part[0].upper() + part[1:])}"
        it = UsdGeom.Xform.Define(self.stage, path)
        it.GetPrim().GetReferences().AddReference(f"./props/{name}/{part}.usdc")
        it.GetPrim().SetInstanceable(True)
        it.AddTranslateOp().Set(Gf.Vec3d(*at))
        it.AddRotateXYZOp().Set(Gf.Vec3f(tilt[0], turn, tilt[1]))
        scale = scale if isinstance(scale, tuple) else (scale,) * 3
        if scale != (1.0,) * 3:
            it.AddScaleOp().Set(Gf.Vec3f(*scale))

    def rect_light(self, name, center, wide, high, facing, color, radiance):
        """A light of the size of a glowing face, just ahead of it, facing along `facing` in degrees about Y."""
        it = UsdLux.RectLight.Define(self.stage, f"/Alley/Lights/{self.number(name)}")
        it.CreateWidthAttr(wide)
        it.CreateHeightAttr(high)
        it.CreateNormalizeAttr(False)
        it.CreateIntensityAttr(2.4 * radiance)
        it.CreateColorAttr(Gf.Vec3f(*color))
        it.AddTranslateOp().Set(Gf.Vec3d(*center))
        it.AddRotateXYZOp().Set(Gf.Vec3f(0, facing, 0))

    def lit_face(self, name, look, center, wide, high, turn, color, radiance, light=True):
        """A glowing face whose front, seen from ahead, faces the way -Z turned `turn` degrees about Y does, and
        the light it gives."""
        a = math.radians(turn)
        front = np.array([-math.sin(a), 0, -math.cos(a)])
        # Right as whoever looks at the face sees it.
        right = np.cross(front, [0, 1, 0]) * -1.0
        up, c = np.array([0, 1.0, 0]), np.asarray(center, "f8")
        corners = [c - right * wide / 2 - up * high / 2, c + right * wide / 2 - up * high / 2, c + right * wide / 2 + up * high / 2, c - right * wide / 2 + up * high / 2]
        mesh(self.stage, f"/Alley/Signs/{self.number(name)}", corners, [[0, 1, 2, 3]], [(0, 0), (1, 0), (1, 1), (0, 1)], f"/Alley/Looks/{look}")
        if light:
            self.rect_light(name, c + front * 0.012, wide, high, turn, color, radiance)

    def hanging_sign(self, look, side, y, z, wide, high, color, radiance, deep=0.16, out=0.12, back=True):
        """A box sign standing out from a wall, lit on both faces, the near one toward the camera."""
        wall = LEFT if side < 0 else RIGHT
        x = wall - side * (out + wide / 2)
        self.of("Metal").box((x - wide / 2 - 0.03, y - high / 2 - 0.03, z - deep / 2), (x + wide / 2 + 0.03, y + high / 2 + 0.03, z + deep / 2))
        for bar in (0.3, -0.3):
            inner, outer = sorted((wall, x))
            self.of("Metal").box((inner, y + bar * high - 0.02, z - 0.02), (outer, y + bar * high + 0.02, z + 0.02))
        self.lit_face(look, look, (x, y, z + deep / 2 + 0.004), wide, high, 180, color, radiance)
        if back:
            self.lit_face(look, look, (x, y, z - deep / 2 - 0.004), wide, high, 0, color, radiance, light=False)

    def wall_sign(self, look, side, y, z, long, high, color, radiance, deep=0.12):
        """A box sign flat on a wall."""
        wall = LEFT if side < 0 else RIGHT
        x = wall - side * deep
        low, high_x = sorted((wall, x))
        self.of("Metal").box((low, y - high / 2 - 0.03, z - long / 2 - 0.03), (high_x, y + high / 2 + 0.03, z + long / 2 + 0.03))
        self.lit_face(look, look, (x - side * 0.004, y, z), long, high, 90 if side > 0 else -90, color, radiance)

    def wall(self, side, look, openings, top, start=NEAR, end=FAR):
        """A wall with openings `(z0, z1, y0, y1)`, each with its sides, 0.22 deep."""
        wall = LEFT if side < 0 else RIGHT
        pieces = self.of(look)
        deep = wall + side * 0.22
        zs = sorted({start, end, *[z for o in openings for z in o[:2]]})
        ys = sorted({0.0, top, *[y for o in openings for y in o[2:]]})
        for z0, z1 in itertools.pairwise(zs):
            for y0, y1 in itertools.pairwise(ys):
                if not any(o[0] <= (z0 + z1) / 2 <= o[1] and o[2] <= (y0 + y1) / 2 <= o[3] for o in openings):
                    pieces.face((wall, y0, z0), (wall, y0, z1), (wall, y1, z1), (wall, y1, z0))
        for z0, z1, y0, y1 in openings:
            pieces.face((wall, y0, z0), (deep, y0, z0), (deep, y1, z0), (wall, y1, z0))
            pieces.face((wall, y0, z1), (deep, y0, z1), (deep, y1, z1), (wall, y1, z1))
            pieces.face((wall, y1, z0), (deep, y1, z0), (deep, y1, z1), (wall, y1, z1))
            pieces.face((wall, y0, z0), (deep, y0, z0), (deep, y0, z1), (wall, y0, z1))

    def window(self, side, z0, z1, y0, y1, look, bars=2):
        wall = LEFT if side < 0 else RIGHT
        glass, frame = wall + side * 0.18, wall + side * 0.15
        self.lit_face("Window", look, (glass + side * 0.03, (y0 + y1) / 2, (z0 + z1) / 2), z1 - z0, y1 - y0, 90 if side > 0 else -90, (1, 1, 1), 1, light=False)
        low, high = sorted((frame, glass))
        metal = self.of("Metal")
        for z in np.linspace(z0, z1, bars + 1):
            metal.box((low, y0, max(z - 0.025, z0)), (high, y1, min(z + 0.025, z1)))
        for y in (y0, (y0 + y1) / 2, y1):
            metal.box((low, max(y - 0.025, y0), z0), (high, min(y + 0.025, y1), z1))
        sill = sorted((wall + side * 0.1, wall - side * 0.06))
        self.of("Concrete").box((sill[0], y0 - 0.07, z0 - 0.06), (sill[1], y0, z1 + 0.06))

    def neon(self, name, color, glow, lines, radius=0.011):
        """Glass tubes along `lines`, that glow."""
        self.look(name, (0.02, 0.02, 0.02), roughness=0.3, emissive=tuple(glow * c for c in color))
        pieces = Pieces()
        for line in lines:
            pieces.tube(line, radius)
        pieces.write(self.stage, f"/Alley/Neon/{name}", f"/Alley/Looks/{name}")

    def write(self):
        for look, pieces in self.pieces.items():
            pieces.write(self.stage, f"/Alley/Built/{look}", f"/Alley/Looks/{look}")
        out = Usd.Stage.CreateNew(str(HERE / "neon_alley.usda"))
        out.GetRootLayer().TransferContent(self.stage.GetRootLayer())
        out.GetRootLayer().Save()


def rounded(points, radius=0.05, steps=5):
    """A line through `points` with its corners rounded."""
    points = [np.asarray(p, "f8") for p in points]
    out = [points[0]]
    for before, at, after in zip(points, points[1:], points[2:]):
        a, b = before - at, after - at
        r = min(radius, np.linalg.norm(a) / 2, np.linalg.norm(b) / 2)
        a, b = at + a / np.linalg.norm(a) * r, at + b / np.linalg.norm(b) * r
        out += [(1 - t) ** 2 * a + 2 * t * (1 - t) * at + t * t * b for t in np.linspace(0, 1, steps)]
    return out + [points[-1]]


#: Letters as the strokes a neon tube is bent into, on a grid 4 wide and 6 high.
LETTERS = {
    "O": [[(1, 0), (3, 0), (4, 1), (4, 5), (3, 6), (1, 6), (0, 5), (0, 1), (1, 0)]],
    "P": [[(0, 0), (0, 6), (4, 6), (4, 3), (0, 3)]],
    "E": [[(4, 0), (0, 0), (0, 6), (4, 6)], [(0, 3), (3, 3)]],
    "N": [[(0, 0), (0, 6), (4, 0), (4, 6)]],
    "B": [[(0, 0), (0, 6), (3, 6), (4, 5), (4, 4), (3, 3), (0, 3)], [(3, 3), (4, 2), (4, 1), (3, 0), (0, 0)]],
    "A": [[(0, 0), (0, 4), (2, 6), (4, 4), (4, 0)], [(0, 2.4), (4, 2.4)]],
    "R": [[(0, 0), (0, 6), (4, 6), (4, 3), (0, 3)], [(1.8, 3), (4, 0)]],
    "2": [[(0, 5), (1, 6), (3, 6), (4, 5), (4, 4), (0, 0), (4, 0)]],
    "4": [[(3, 0), (3, 6), (0, 2), (4, 2)]],
    "H": [[(0, 0), (0, 6)], [(4, 0), (4, 6)], [(0, 3), (4, 3)]],
}


def lettering(text, place, high):
    """The lines of `text`, `high` tall, each point put in the alley by `place(across, up)`."""
    unit, lines, x = high / 6, [], 0.0
    for letter in text:
        for stroke in LETTERS.get(letter, []):
            lines.append(rounded([place((x + a) * unit, b * unit) for a, b in stroke], unit * 0.7))
        x += 5.6
    return lines


def build(downloads: Path):
    alley = Alley(downloads)
    stage = alley.stage
    P = lambda *a, **k: Prop(downloads, *a, **k)
    P("exterior_aircon_unit", {"unit": ["exterior_aircon_unit"], "unit_rusted": ["exterior_aircon_unit_rusted"]})
    P("modular_fire_escape", {"platform": ["modular_fire_escape_platform_middle"], "railing": ["modular_fire_escape_railing_middle"],
                              "stairs": ["modular_fire_escape_stairs"], "ladder": ["modular_fire_escape_ladder_bottom"]})
    P("rollershutter_door", {"shutter": ["rollershutter_door"], "shutter_painted": ["rollershutter_door_graffiti"]})
    P("rollershutter_window_01", {"wide_shutter": ["rollershutter_window_01"], "wide_shutter_painted": ["rollershutter_window_01_graffiti"]})
    P("utility_box_01", {"cabinet": ["utility_box_01_box"]})
    P("trashbag", {"bag": ["trashbag"]})
    P("metal_trash_can", {"can": ["metal_trash_can", "metal_trash_can_handle_left", "metal_trash_can_handle_right", "metal_trash_can_lid"],
                          "can_rusted": ["metal_trash_can_rust", "metal_trash_can_rust_handle_left", "metal_trash_can_rust_handle_right", "metal_trash_can_rust_lid"]})
    P("industrial_caged_sconce", {"lamp": ["industrial_caged_sconce_b"]})
    P("security_camera_02", {"eye": ["security_camera_02", "security_camera_02_mount"]})
    P("plastic_crate_01", {"crate": ["plastic_crate_01"]})
    P("cardboard_box_01", {"carton": ["cardboard_box_01"]})
    P("metal_stool_01", {"stool": ["metal_stool_01"]})
    P("water_manhole_cover", {"manhole": ["water_manhole_cover", "water_manhole_cover_frame"]})
    P("modular_airduct_rectangular_01", {"duct": ["modular_airduct_rectangular_01_tripple_01"], "duct_vent": ["modular_airduct_rectangular_01_bend_01"]})
    P("modular_pipes", {"pipe": ["pipe_200cm_metal"], "pipe_valve": ["pipe_valve_small_1_metal"], "pipe_bend": ["pipe_turn_long_metal"], "pipe_holder": ["pipe_support_metal"]})

    # The road, in three lengths whose pictures get coarser with distance, and the raised sides.
    for name, start, end, per_meter, wetness, seed in (("RoadNear", 6.0, -3.0, 440, 0.46, 5), ("RoadMiddle", -3.0, -13.0, 220, 0.48, 9), ("RoadFar", -13.0, -40.0, 72, 0.5, 13)):
        wide = 2 * CURB
        color, rough, normal = wet_ground(downloads, name.lower(), "asphalt_02", wide, start - end, per_meter, 1.9, wetness, seed)
        alley.look(name, color, roughness=(rough, "r"), normal=normal, ior=1.33)
        nx, nz = 6, 18
        xs, zs = np.linspace(-CURB, CURB, nx + 1), np.linspace(start, end, nz + 1)
        points = [(x, 0.0, z) for z in zs for x in xs]
        st = [((x + CURB) / wide, 1 - (start - z) / (start - end)) for z in zs for x in xs]
        faces = [[j * (nx + 1) + i, j * (nx + 1) + i + 1, (j + 1) * (nx + 1) + i + 1, (j + 1) * (nx + 1) + i] for j in range(nz) for i in range(nx)]
        mesh(stage, f"/Alley/Ground/{name}", points, faces, st, f"/Alley/Looks/{name}")
    color, rough, normal = wet_ground(downloads, "pavement", "concrete_pavement", 0.75 * 2, 9.0, 330, 1.5, 0.2, 21)
    alley.look("Pavement", color, roughness=(rough, "r"), normal=normal, ior=1.33)
    alley.downloaded_look("Concrete", "concrete_wall_008", 2.4, tint=0.42)
    alley.downloaded_look("Brick", "factory_brick", 1.5, tint=0.6)
    alley.downloaded_look("Plaster", "worn_plaster_wall", 3.0, tint=0.42)
    alley.downloaded_look("Tiles", "long_white_tiles", 1.5, tint=0.55)
    alley.downloaded_look("Iron", "corrugated_iron_02", 1.6, tint=0.5)
    alley.look("Metal", (0.035, 0.037, 0.042), roughness=0.38, metallic=0.85)
    alley.look("Cable", (0.012, 0.012, 0.013), roughness=0.45)
    alley.look("Canvas", (0.17, 0.018, 0.02), roughness=0.7)
    alley.look("Glass", (0.01, 0.012, 0.016), roughness=0.03, metallic=0.0, ior=1.52)
    pavement = Pieces()
    for side in (-1, 1):
        wall = LEFT if side < 0 else RIGHT
        for z in (6.0, -3.0, -12.0, -21.0):
            a, b = side * CURB, wall
            u = (0.0, 0.5) if side < 0 else (0.5, 1.0)
            pavement.face((a, CURB_HEIGHT, z), (b, CURB_HEIGHT, z), (b, CURB_HEIGHT, z - 9), (a, CURB_HEIGHT, z - 9), [(u[0], 1), (u[1], 1), (u[1], 0), (u[0], 0)])
        low, high = sorted((side * CURB, side * (CURB + 0.14)))
        alley.of("Concrete").box((low, -0.05, FAR), (high, CURB_HEIGHT + 0.006, 6.0))
    pavement.write(stage, "/Alley/Ground/Pavement", "/Alley/Looks/Pavement")
    alley.prop("water_manhole_cover", "manhole", (0.55, 0.0, 0.6), 20)
    alley.prop("water_manhole_cover", "manhole", (-0.5, 0.0, -9.5), 70)

    # What shows behind the windows.
    rng = np.random.default_rng(3)
    for name, warm, glow in (("WindowWarm", (1.0, 0.62, 0.28), 1.1), ("WindowCold", (0.45, 0.75, 1.0), 0.7), ("WindowDark", (0.12, 0.16, 0.22), 0.06)):
        h, w = 512, 512
        held = np.ones((h, w, 3), "f4") * np.array(warm, "f4") * (0.55 + 0.45 * np.linspace(0, 1, h)[::-1, None, None])
        for _ in range(9):
            x, y, a, b = rng.integers(0, w), rng.integers(h // 3, h), rng.integers(20, 90), rng.integers(60, 260)
            held[y:y + b, x:x + a] *= rng.uniform(0.1, 0.6)
        held[:, :: 26] *= 0.8
        blurred = Image.fromarray(np.uint8(np.clip(held, 0, 1) * 255)).filter(ImageFilter.GaussianBlur(5))
        alley.look(name, (0.02, 0.02, 0.025), roughness=0.06, emissive=save(f"{name.lower()}.jpg", np.asarray(blurred, "f4") / 255), glow=glow)

    # Left: brick, with a painted shutter, the noodle bar and flats above.
    left_windows = [(z, z + 1.1, y, y + 1.5) for y in (4.1, 7.1) for z in (-1.9, -5.0, -8.4, -14.6, -18.6, -22.4)]
    bar = (-6.4, -3.1, 0.95, 2.45)
    left_doors = [(0.35, 2.55, CURB_HEIGHT, 2.5), (-8.3, -7.3, CURB_HEIGHT, 2.3), (-13.5, -11.3, CURB_HEIGHT, 2.5), (-19.0, -18.0, CURB_HEIGHT, 2.3)]
    alley.wall(-1, "Brick", [*left_windows, bar, *left_doors], 10.5)
    # Right: rendered wall, a tiled front, an electronics shop's screens.
    right_windows = [(z, z + 1.25, y, y + 1.4) for y in (3.9, 6.8) for z in (0.6, -3.2, -6.8, -11.2, -15.6, -20.4)]
    screens = (-5.9, -2.9, 0.75, 2.55)
    right_doors = [(1.1, 2.1, CURB_HEIGHT, 2.35), (-9.4, -7.2, CURB_HEIGHT, 2.5), (-14.2, -13.2, CURB_HEIGHT, 2.3), (-18.6, -16.4, CURB_HEIGHT, 2.5)]
    alley.wall(1, "Plaster", [*right_windows, screens, *right_doors], 11.5)
    looks = ["WindowWarm", "WindowDark", "WindowCold", "WindowDark", "WindowWarm", "WindowDark"]
    for i, (z0, z1, y0, y1) in enumerate(left_windows):
        alley.window(-1, z0, z1, y0, y1, looks[(i * 5 + i // 6) % 6])
    for i, (z0, z1, y0, y1) in enumerate(right_windows):
        alley.window(1, z0, z1, y0, y1, looks[(i * 5 + 2 + i // 6) % 6])
    for side, doors in ((-1, left_doors), (1, right_doors)):
        wall = LEFT if side < 0 else RIGHT
        for i, (z0, z1, y0, y1) in enumerate(doors):
            if z1 - z0 > 1.5:
                painted = "_painted" if i % 2 == (0 if side < 0 else 1) else ""
                alley.prop("rollershutter_door", f"shutter{painted}", (wall + side * 0.2, y0, (z0 + z1) / 2), 90 if side < 0 else -90, ((z1 - z0) / 1.08, (y1 - y0) / 2.4, 0.55))
            else:
                low, high = sorted((wall + side * 0.12, wall + side * 0.17))
                alley.of("Metal").box((low, y0, z0), (high, y1, z1))
                alley.of("Metal").box((wall + side * 0.12 - 0.06 * side - 0.012, 1.05, z0 + 0.1), (wall + side * 0.12 - 0.06 * side + 0.012, 1.3, z0 + 0.13))
    # Bands of concrete, a tiled base and a cornice, so neither wall is one flat face.
    for side in (-1, 1):
        wall = LEFT if side < 0 else RIGHT
        for y, out, high in ((3.35, 0.07, 0.16), (6.35, 0.05, 0.12), (10.3 if side < 0 else 11.3, 0.18, 0.3)):
            low, top = sorted((wall, wall - side * out))
            alley.of("Concrete").box((low, y, FAR), (top, y + high, NEAR))
        for z in (3.1, -2.45, -10.2, -15.4, -20.0, -24.8) if side < 0 else (2.7, -2.4, -6.3, -10.4, -15.0, -19.4, -25.0):
            low, top = sorted((wall, wall - side * 0.1))
            alley.of("Brick" if side < 0 else "Concrete").box((low, 0.0, z - 0.22), (top, 10.2, z + 0.22))
    alley.of("Tiles").box((RIGHT - 0.03, CURB_HEIGHT, -6.08), (RIGHT, 0.75, -2.62))
    alley.of("Tiles").box((LEFT, CURB_HEIGHT, -10.0), (LEFT + 0.03, 0.95, -2.67))

    # The noodle bar: a lit room behind a counter, a canvas awning, stools and lanterns.
    z0, z1, y0, y1 = bar
    room = LEFT - 1.5
    tiles = alley.of("Tiles")
    tiles.face((room, 0.4, z0), (room, 0.4, z1), (room, 2.75, z1), (room, 2.75, z0))
    for z in (z0, z1):
        tiles.face((LEFT - 0.2, 0.4, z), (room, 0.4, z), (room, 2.75, z), (LEFT - 0.2, 2.75, z))
    alley.of("Concrete").box((room, 0.35, z0), (LEFT - 0.2, 0.4, z1))
    alley.of("Concrete").box((room, 2.75, z0), (LEFT - 0.2, 2.8, z1))
    alley.look("Wood", (0.13, 0.05, 0.022), roughness=0.33)
    alley.of("Wood").box((LEFT - 0.35, y0 - 0.05, z0), (LEFT + 0.34, y0 + 0.02, z1))
    for shelf in (1.45, 1.85, 2.2):
        alley.of("Wood").box((room, shelf, z0 + 0.1), (room + 0.28, shelf + 0.03, z1 - 0.1))
    alley.look("Bottle", (0.05, 0.11, 0.04), roughness=0.08)
    alley.look("BottleBrown", (0.16, 0.05, 0.015), roughness=0.1)
    for i in range(54):
        z, y = z0 + 0.2 + (i % 18) * 0.17 + rng.uniform(-0.03, 0.03), (1.48, 1.88, 2.23)[i // 18]
        high = rng.uniform(0.16, 0.28)
        alley.of("Bottle" if rng.random() < 0.5 else "BottleBrown").tube([(room + 0.14, y, z), (room + 0.14, y + high * 0.65, z), (room + 0.14, y + high * 0.651, z)], 0.035, 7)
        alley.of("Bottle").tube([(room + 0.14, y + high * 0.65, z), (room + 0.14, y + high, z)], 0.013, 6)
    alley.look("BarLamp", (1, 1, 1), emissive=(9.0, 5.2, 2.2))
    lamp = Pieces()
    lamp.box((room + 0.5, 2.68, z0 + 0.3), (room + 0.72, 2.71, z1 - 0.3))
    lamp.write(stage, "/Alley/Signs/BarLamp", "/Alley/Looks/BarLamp")
    it = UsdLux.RectLight.Define(stage, "/Alley/Lights/Bar")
    it.CreateWidthAttr(0.5)
    it.CreateHeightAttr(z1 - z0 - 0.5)
    it.CreateIntensityAttr(16.0)
    it.CreateColorAttr(Gf.Vec3f(1.0, 0.58, 0.25))
    it.AddTranslateOp().Set(Gf.Vec3d(LEFT - 0.62, 2.66, (z0 + z1) / 2))
    it.AddRotateXYZOp().Set(Gf.Vec3f(-90, 0, 0))
    awning = alley.of("Canvas")
    for i in range(12):
        a, b = z0 - 0.15 + i * (z1 - z0 + 0.3) / 12, z0 - 0.15 + (i + 1) * (z1 - z0 + 0.3) / 12
        awning.face((LEFT, 2.95, a), (LEFT, 2.95, b), (LEFT + 0.95, 2.58, b), (LEFT + 0.95, 2.58, a))
        awning.face((LEFT + 0.95, 2.58, a), (LEFT + 0.95, 2.58, b), (LEFT + 0.96, 2.40, b), (LEFT + 0.96, 2.40, a))
    for i in range(4):
        alley.prop("metal_stool_01", "stool", (LEFT + 0.56, CURB_HEIGHT, z0 + 0.45 + i * 0.78), i * 31, 0.92)
    paper = np.zeros((512, 1024, 3), "f4")
    up = np.linspace(1, 0, 512)[:, None]
    lit = (0.35 + 0.65 * np.exp(-((up - 0.42) / 0.3) ** 2)) * (0.72 + 0.28 * np.abs(np.sin(up * math.pi * 11)) ** 0.6)
    paper[:] = lit[..., None] * np.array([1.0, 0.36, 0.13], "f4")
    ink = Image.fromarray(np.uint8(paper * 255))
    for at in (128, 640):
        words(ImageDraw.Draw(ink), (at, 90, at + 256, 440), "麺", (40, 4, 2), JAPANESE)
    paper = np.asarray(ink, "f4") / 255
    paper[:28] = paper[-28:] = 0.004
    alley.look("Lantern", (0.3, 0.05, 0.03), roughness=0.8, emissive=save("lantern.jpg", paper), glow=3.4)
    for i in range(4):
        z = z0 + 0.35 + i * 0.87
        turn = np.linspace(0, 2 * math.pi, 25)
        ring = [(0.045, 0.0), (0.11, 0.03), (0.145, 0.10), (0.15, 0.17), (0.145, 0.24), (0.11, 0.31), (0.045, 0.34)]
        points = [(LEFT + 0.78 + r * math.cos(t), 2.02 + y, z + r * math.sin(t)) for r, y in ring for t in turn]
        faces = [[a * 25 + b, a * 25 + b + 1, (a + 1) * 25 + b + 1, (a + 1) * 25 + b] for a in range(6) for b in range(24)]
        st = [(-t / (2 * math.pi) + 0.25, y / 0.34) for _, y in ring for t in turn]
        mesh(stage, f"/Alley/Lanterns/Lantern{i}", points, faces, st, "/Alley/Looks/Lantern")
        alley.of("Cable").tube([(LEFT + 0.78, 2.36, z), (LEFT + 0.78, 2.62, z)], 0.006)

    # The electronics shop: a wall of screens behind glass.
    z0, z1, y0, y1 = screens
    alley.of("Metal").box((RIGHT + 0.16, y0, z0), (RIGHT + 0.6, y0 + 0.02, z1))
    alley.lit_face("ScreenWall", "ScreenWall", (RIGHT + 0.15, (y0 + y1) / 2, (z0 + z1) / 2), z1 - z0, y1 - y0, 90, (0.3, 0.7, 1.0), 2.6)
    for i in range(1, 4):
        z = z0 + i * (z1 - z0) / 4
        alley.of("Metal").box((RIGHT + 0.10, y0, z - 0.02), (RIGHT + 0.145, y1, z + 0.02))
    alley.of("Metal").box((RIGHT + 0.10, (y0 + y1) / 2 - 0.02, z0), (RIGHT + 0.145, (y0 + y1) / 2 + 0.02, z1))

    # The signs' faces.
    pink, cyan, amber, _red, white, _green, violet = (1, 0.13, 0.45), (0.1, 0.85, 1), (1, 0.55, 0.1), (1, 0.07, 0.05), (0.95, 0.97, 1), (0.15, 1, 0.45), (0.5, 0.2, 1)
    c = lambda t: tuple(int(255 * v) for v in t)
    faces = {
        "SignHotel": ((300, 1400), (28, 2, 16), [((.1, .03, .9, .80), "ホテル銀河", c((1, .35, .62)), True), ((.1, .84, .9, .96), "24H", c(cyan), False)], c(pink), 9),
        "SignDenno": ((300, 1100), (2, 20, 30), [((.1, .04, .9, .96), "電脳市場", c((.55, .98, 1)), True)], c(cyan), 8),
        "SignSake": ((420, 420), (150, 10, 6), [((.12, .1, .88, .9), "酒", (255, 236, 200), False)], None, 6),
        "SignKaraoke": ((300, 1300), (30, 18, 2), [((.1, .04, .9, .96), "カラオケ", c((1, .74, .2)), True)], c(amber), 8),
        "SignPharmacy": ((420, 420), (4, 60, 26), [((.12, .1, .88, .9), "薬", (220, 255, 230), False)], (210, 255, 225), 6),
        "SignNoodles": ((1600, 300), (120, 8, 6), [((.03, .08, .62, .92), "ラーメン横丁", (255, 240, 214), False), ((.65, .22, .97, .80), "NOODLES", c((1, .8, .35)), False)], (255, 214, 150), 6),
        "SignParts": ((1500, 260), (6, 10, 34), [((.02, .1, .5, .9), "PARTS+", c(white), False), ((.52, .1, .98, .9), "電子部品", c(cyan), False)], c(violet), 6),
        "SignHostel": ((900, 260), (30, 30, 34), [((.05, .15, .95, .85), "SLEEP 3F", (250, 250, 255), False)], None, 4),
    }
    for name, (size, back, parts, border, glow) in faces.items():
        alley.look(name, (0.03, 0.03, 0.03), roughness=0.18, emissive=sign_picture(name.lower(), size, back, parts, border), glow=glow)
    # Faces a live picture is wired into; these pictures stand in for it.
    live = {
        "Billboard": ((1280, 720), (4, 6, 30), [((.05, .1, .95, .6), "NEO TATO", c((1, .3, .6)), False), ((.05, .62, .95, .9), "明日はもう来ている", c(cyan), False)], None, 7),
        "ScreenWall": ((1280, 720), (4, 30, 60), [((.05, .2, .95, .8), "8K 120Hz", c(cyan), False)], None, 5),
        "SignTicker": ((1600, 160), (10, 2, 0), [((.02, .1, .98, .9), "本日開店 OPEN ALL NIGHT 24H", c(amber), False)], None, 8),
        "SignGirder": ((480, 1280), (20, 0, 40), [((.08, .05, .92, .95), "未来都市", c((.8, .4, 1)), True)], c(violet), 8),
    }
    for name, (size, back, parts, border, glow) in live.items():
        alley.look(name, (0.03, 0.03, 0.03), roughness=0.12, emissive=sign_picture(name.lower(), size, back, parts, border, tubes=0.0), glow=glow)

    sign_picture("running_words", (4800, 256), (0, 0, 0), [((.0, .08, .33, .92), "本日開店", c(amber), False), ((.34, .08, .66, .92), "OPEN ALL NIGHT", c((1, .25, .5)), False), ((.67, .08, .99, .92), "電子部品 24H", c(cyan), False)], None, tubes=0.0)

    # Signs out from the walls, one behind another down the alley.
    alley.hanging_sign("SignHotel", 1, 4.75, -1.4, 0.62, 2.7, (1, .16, .36), 2.6)
    alley.hanging_sign("SignSake", -1, 3.75, -2.7, 0.66, 0.66, (1, .16, .08), 3.2)
    alley.hanging_sign("SignGirder", -1, 5.35, -7.2, 0.95, 2.5, (.5, .16, 1), 2.6)
    alley.hanging_sign("SignDenno", 1, 4.6, -6.55, 0.66, 2.35, (.12, .8, 1), 2.8)
    alley.hanging_sign("SignPharmacy", 1, 3.0, -10.6, 0.62, 0.62, (.2, 1, .5), 3.0)
    alley.hanging_sign("SignKaraoke", -1, 4.5, -11.0, 0.62, 2.5, (1, .5, .1), 2.8)
    alley.hanging_sign("SignHostel", 1, 3.45, -14.6, 1.3, 0.4, (.9, .93, 1), 2.2)
    alley.hanging_sign("SignSake", 1, 5.0, -16.0, 0.8, 0.8, (1, .16, .08), 3.2)
    alley.hanging_sign("SignDenno", -1, 4.9, -17.2, 0.75, 2.6, (.12, .8, 1), 2.8)
    alley.hanging_sign("SignHotel", 1, 5.2, -20.0, 0.75, 3.1, (1, .16, .36), 2.6)
    alley.wall_sign("SignNoodles", -1, 3.32, -4.75, 3.2, 0.6, (1, .22, .1), 2.8)
    alley.wall_sign("SignParts", 1, 2.98, -4.4, 3.0, 0.5, (.35, .5, 1), 2.6)
    alley.wall_sign("SignTicker", 1, 2.8, -8.3, 2.6, 0.26, (1, .5, .08), 2.6)

    # A lit cube that turns over the road while the scene's own animation plays.
    alley.look("SignCube", (0.03, 0.03, 0.03), roughness=0.18, emissive=sign_picture("signcube", (512, 512), (4, 30, 44), [((.08, .12, .92, .62), "24H", c((1, .9, .5)), False), ((.08, .62, .92, .9), "営業中", c(pink), False)], c(cyan), tubes=0.0), glow=6)
    cube = UsdGeom.Xform.Define(stage, "/Alley/Cube")
    cube.AddTranslateOp().Set(Gf.Vec3d(0.95, 3.05, -8.9))
    spin = cube.AddRotateYOp()
    spin.Set(24.0)
    for code in range(0, 1501, 375):
        spin.Set(24.0 + 360.0 * code / 375, code)
    half, body = 0.36, Pieces()
    body.box((-half, -half, -half), (half, half, half))
    body.box((-half - 0.03, half, -half - 0.03), (half + 0.03, half + 0.05, half + 0.03))
    body.box((-half - 0.03, -half - 0.05, -half - 0.03), (half + 0.03, -half, half + 0.03))
    body.tube([(0, half, 0), (0, half + 1.6, 0)], 0.018)
    body.write(stage, "/Alley/Cube/Body", "/Alley/Looks/Metal")
    corners, cube_faces, st = [], [], []
    for i in range(4):
        a = math.pi / 2 * i
        ahead, across = np.array([math.sin(a), 0, math.cos(a)]), np.array([math.cos(a), 0, -math.sin(a)])
        for u, v in ((0, 0), (1, 0), (1, 1), (0, 1)):
            corners.append(ahead * (half + 0.004) + across * (2 * u - 1) * half + np.array([0, (2 * v - 1) * half, 0]))
            st.append((u, v))
        cube_faces.append([4 * i, 4 * i + 1, 4 * i + 2, 4 * i + 3])
    mesh(stage, "/Alley/Cube/Faces", corners, cube_faces, st, "/Alley/Looks/SignCube")

    # Neon bent into words and shapes.
    on_right = lambda z, y, out=0.09: (lambda a, b: (RIGHT - out, y + b, z + a))
    on_left = lambda z, y, out=0.09: (lambda a, b: (LEFT + out, y + b, z - a))
    alley.neon("NeonOpen", (1, .09, .16), 26, lettering("OPEN", on_right(-0.95, 1.75), 0.34))
    alley.neon("NeonOpenRing", (.08, .6, 1), 22, [rounded([on_right(-0.95, 1.75)(a, b) for a, b in ((-.12, -.12), (1.36, -.12), (1.36, .46), (-.12, .46), (-.12, -.12))], .12)])
    alley.neon("NeonBar", (.1, .75, 1), 26, lettering("BAR", on_left(-7.0, 2.65), 0.5))
    arrow = [(0, .3), (.9, .3), (.9, .1), (1.3, .45), (.9, .8), (.9, .6), (0, .6), (0, .3)]
    alley.neon("NeonArrow", (1, .42, .05), 24, [rounded([on_left(2.9, 3.0)(a * 0.9, b * 0.9) for a, b in arrow], .04)])
    bowl = [(-.42, .28), (-.3, .02), (-.14, -.08), (.14, -.08), (.3, .02), (.42, .28), (-.42, .28)]
    steam = [[(x + .045 * math.sin(t * 6), .36 + t * .32) for t in np.linspace(0, 1, 14)] for x in (-.18, 0, .18)]
    alley.neon("NeonBowl", (1, .16, .5), 24, [[on_left(-8.9, 2.75)(a, b) for a, b in bowl]])
    alley.neon("NeonSteam", (.85, .92, 1), 14, [[on_left(-8.9, 2.75)(a, b) for a, b in line] for line in steam])
    for i, (y, color) in enumerate(((3.62, (1, .08, .42)), (3.72, (.08, .55, 1)))):
        alley.neon(f"NeonLine{i}", color, 12, [[(RIGHT - .1, y, 6.0), (RIGHT - .1, y, 3.1), (RIGHT - .1, y, -.6)]], 0.013)

    # What hangs on the walls and lies about.
    for i, (side, y, z, rusted) in enumerate(((-1, 5.75, -3.1, 0), (-1, 5.75, -4.2, 1), (1, 5.6, -5.0, 0), (1, 5.6, -8.9, 1), (-1, 8.8, -9.5, 0), (1, 8.4, -2.4, 0), (-1, 5.8, -12.4, 0), (1, 5.6, -13.4, 1), (-1, 6.0, -20.8, 1), (1, 2.9, 0.15, 1))):
        wall = LEFT if side < 0 else RIGHT
        alley.prop("exterior_aircon_unit", "unit_rusted" if rusted else "unit", (wall - side * 0.27, y, z), 90 if side < 0 else -90)
        low, high = sorted((wall, wall - side * 0.45))
        for dz in (-0.3, 0.3):
            alley.of("Metal").box((low, y - 0.36, z + dz - 0.02), (high, y - 0.32, z + dz + 0.02))
    for level in range(2):
        alley.prop("modular_fire_escape", "platform", (RIGHT - 0.52, 3.72 + 3.0 * level, -11.9), -90)
        alley.prop("modular_fire_escape", "railing", (RIGHT - 0.52, 4.7 + 3.0 * level, -11.9), -90)
    alley.prop("modular_fire_escape", "stairs", (RIGHT - 0.52, 6.0, -11.9), -90)
    for side, z, first in ((-1, 3.55, 0), (-1, -9.35, 1), (1, 3.0, 0), (1, -6.65, 0), (1, -15.2, 0)):
        wall = LEFT if side < 0 else RIGHT
        alley.prop("modular_pipes", "pipe_valve", (wall - side * 0.14, CURB_HEIGHT, z), 90 * side)
        for i in range(5):
            alley.prop("modular_pipes", "pipe", (wall - side * 0.14, CURB_HEIGHT + 0.4 + 2 * i, z), 0)
            alley.prop("modular_pipes", "pipe_holder", (wall, 1.4 + 2 * i, z), 90 if side < 0 else -90)
    for i in range(3):
        alley.prop("modular_airduct_rectangular_01", "duct", (LEFT + 0.36, 8.9, -12.0 - 1.8 * i), 0)
    alley.prop("utility_box_01", "cabinet", (RIGHT - 0.26, CURB_HEIGHT, 0.35), -90)
    alley.prop("utility_box_01", "cabinet", (LEFT + 0.26, CURB_HEIGHT, -10.7), 90)
    alley.prop("metal_trash_can", "can", (LEFT + 0.42, CURB_HEIGHT, -0.35), 40, 0.92)
    alley.prop("metal_trash_can", "can_rusted", (LEFT + 0.40, CURB_HEIGHT, -1.05), 110, 0.92)
    for x, z, turn, size in ((LEFT + 0.95, -0.95, 20, 1.0), (LEFT + 0.42, -1.75, 150, 1.1), (LEFT + 0.88, -1.62, 260, 0.85), (RIGHT - 0.35, -10.1, 80, 1.1), (RIGHT - 0.7, -10.6, 10, 0.95)):
        alley.prop("trashbag", "bag", (x, CURB_HEIGHT, z), turn, size)
    for i, (x, y, z, turn) in enumerate(((RIGHT - 0.3, 0, -0.55, 4), (RIGHT - 0.32, 0.26, -0.56, 12), (RIGHT - 0.28, 0.52, -0.54, -5), (RIGHT - 0.62, 0, -0.62, 78), (LEFT + 0.3, 0, -6.75, 8), (LEFT + 0.31, 0.26, -6.74, -6), (LEFT + 0.3, 0, -7.1, 95))):
        alley.prop("plastic_crate_01", "crate", (x, CURB_HEIGHT + y, z), turn)
    alley.prop("cardboard_box_01", "carton", (RIGHT - 0.36, CURB_HEIGHT + 0.18, -1.9), 30, 1.05)
    alley.prop("cardboard_box_01", "carton", (RIGHT - 0.40, CURB_HEIGHT + 0.53, -1.93), 65, 0.95)
    alley.prop("security_camera_02", "eye", (RIGHT - 0.17, 3.0, -2.3), -60)
    for side, y, z in ((1, 2.62, 1.6), (-1, 2.6, -7.8), (1, 2.6, -13.7), (-1, 2.6, -18.5)):
        wall = LEFT if side < 0 else RIGHT
        alley.prop("industrial_caged_sconce", "lamp", (wall, y, z), 90 if side < 0 else -90, 1.1)
        it = UsdLux.SphereLight.Define(stage, f"/Alley/Lights/{alley.number('Sconce')}")
        it.CreateRadiusAttr(0.05)
        it.CreateNormalizeAttr(False)
        it.CreateIntensityAttr(190.0)
        it.CreateColorAttr(Gf.Vec3f(1.0, 0.72, 0.42))
        it.AddTranslateOp().Set(Gf.Vec3d(wall - side * 0.32, y - 0.02, z))

    # Cables across the alley, each hanging by its own weight.
    cable = alley.of("Cable")
    for i in range(26):
        a = np.array([LEFT, rng.uniform(4.2, 9.5), rng.uniform(-22, 1.5)])
        b = np.array([RIGHT, a[1] + rng.uniform(-1.2, 1.2), a[2] + rng.uniform(-3, 3)])
        sag = rng.uniform(0.25, 0.9)
        cable.tube([a + (b - a) * t - np.array([0, 4 * sag * t * (1 - t), 0]) for t in np.linspace(0, 1, 18)], rng.choice([0.008, 0.012, 0.018]))
    for side in (-1, 1):
        wall = LEFT if side < 0 else RIGHT
        for i in range(5):
            y = 3.55 + i * 0.045
            zs = np.linspace(6, FAR, 60)
            cable.tube([(wall - side * 0.12, y - 0.10 * abs(math.sin(z * 1.1 + i * 0.4)), z) for z in zs], 0.011)

    # The street the alley opens on: a tower front with the great screen, and its glow.
    alley.of("Concrete").box((-9, 0, -34.4), (9, 16, -34.0))
    for x in np.arange(-8.4, 8.5, 1.4):
        alley.of("Metal").box((x - 0.06, 0, -34.0), (x + 0.06, 16, -33.86))
    for i, (x, y) in enumerate((x, y) for y in (1.0, 9.6, 11.6, 13.6) for x in np.arange(-7.7, 8, 1.4)):
        alley.lit_face("Tower", looks[(i * 7 + i // 11) % 6], (x, y + 0.6, -33.98), 1.1, 1.2, 180, (1, 1, 1), 1, light=False)
    alley.lit_face("Billboard", "Billboard", (0.0, 5.6, -33.7), 8.0, 4.5, 180, (.6, .25, .8), 3.2)
    alley.of("Concrete").box((-9, -0.06, -34), (9, -0.004, FAR))
    # Behind the camera: the way in, closed by a wall whose lit sign only what is wet or shiny shows.
    alley.of("Brick").box((LEFT, 0, NEAR), (RIGHT, 10.5, NEAR + 0.2))
    alley.lit_face("SignKaraoke", "SignKaraoke", (-1.2, 4.0, NEAR - 0.05), 0.9, 3.4, 0, (1, .5, .1), 2.8)
    alley.lit_face("SignDenno", "SignDenno", (1.1, 4.2, NEAR - 0.05), 0.9, 3.2, 0, (.12, .8, 1), 2.8)

    sky = UsdLux.DomeLight.Define(stage, "/Alley/Lights/Sky")
    sky.CreateIntensityAttr(1.0)
    sky.CreateColorAttr(Gf.Vec3f(0.018, 0.026, 0.05))
    camera = UsdGeom.Camera.Define(stage, "/Alley/Shot")
    camera.CreateFocalLengthAttr(24.0)
    camera.CreateHorizontalApertureAttr(36.0)
    camera.CreateVerticalApertureAttr(20.25)
    camera.CreateClippingRangeAttr(Gf.Vec2f(0.05, 120))
    # It stands still, and walks down the alley and back while its time samples play, one a frame drawn.
    place, turn = camera.AddTranslateOp(), camera.AddRotateXYZOp()
    place.Set(Gf.Vec3d(0.35, 1.0, 3.9))
    turn.Set(Gf.Vec3f(3.0, 3.0, 0))
    stage.SetStartTimeCode(0)
    stage.SetEndTimeCode(1500)
    stage.SetTimeCodesPerSecond(60)
    for code in range(0, 1501, 15):
        way = 0.5 - 0.5 * math.cos(2 * math.pi * code / 1500)
        sway = math.sin(2 * math.pi * code / 750)
        place.Set(Gf.Vec3d(0.35 - 0.55 * way + 0.05 * sway, 1.0 + 0.25 * way, 3.9 - 6.5 * way), code)
        turn.Set(Gf.Vec3f(3.0 + 1.5 * way, 3.0 - 11.0 * sway * way, 0), code)
    alley.write()


if __name__ == "__main__":
    build(Path(sys.argv[1]))
