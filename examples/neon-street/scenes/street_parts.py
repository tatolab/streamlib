# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What the neon street is built from: downloaded models and materials, wet ground, lit signs, neon tubes
and smooth bodies, each written as USD. Meters, Y up."""

from __future__ import annotations

import itertools
import json
import math
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont
from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux, UsdShade, Vt

HERE = Path(__file__).resolve().parent
JAPANESE = "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf"
LATIN = "/usr/share/fonts/opentype/inter/Inter-Black.otf"

#: The faces of the buildings, the near end behind the camera, the far end, and the road's half width.
LEFT, RIGHT, NEAR, FAR = -9.0, 9.0, 16.0, -92.0
CURB = 6.0
CURB_HEIGHT = 0.14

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


def fewer_triangles(points, normals, st, faces, share):
    """`share` of the triangles of a mesh, picked by Blender's Decimate modifier, with the places on its
    pictures kept and its edges as sharp as they were."""
    import bpy

    _, first, welded = np.unique(np.round(points, 6), axis=0, return_index=True, return_inverse=True)
    welded = welded.reshape(-1)[faces]
    whole = (welded[:, 0] != welded[:, 1]) & (welded[:, 1] != welded[:, 2]) & (welded[:, 2] != welded[:, 0])
    held = bpy.data.meshes.new("fewer")
    held.from_pydata(points[first].tolist(), [], welded[whole].tolist())
    held.uv_layers.new(name="st").data.foreach_set("uv", st[faces[whole].reshape(-1)].astype("f4").reshape(-1))
    held.shade_smooth()
    held.set_sharp_from_angle(angle=math.radians(38))
    it = bpy.data.objects.new("fewer", held)
    bpy.context.scene.collection.objects.link(it)
    it.modifiers.new("Decimate", "DECIMATE").ratio = share
    made = it.evaluated_get(bpy.context.evaluated_depsgraph_get()).to_mesh()
    made.calc_loop_triangles()
    corners, count = np.empty(len(made.loop_triangles) * 3, "i4"), len(made.loops)
    made.loop_triangles.foreach_get("loops", corners)
    at, ways, places, vertex = np.empty(len(made.vertices) * 3, "f4"), np.empty(count * 3, "f4"), np.empty(count * 2, "f4"), np.empty(count, "i4")
    made.vertices.foreach_get("co", at)
    made.corner_normals.foreach_get("vector", ways)
    made.uv_layers[0].data.foreach_get("uv", places)
    made.loops.foreach_get("vertex_index", vertex)
    each = np.concatenate([at.reshape(-1, 3)[vertex], ways.reshape(-1, 3), places.reshape(-1, 2)], 1)
    bpy.data.objects.remove(it)
    bpy.data.meshes.remove(held)
    each, place = np.unique(np.round(each, 5), axis=0, return_inverse=True)
    return each[:, :3].astype("f8"), each[:, 3:6].astype("f8"), each[:, 6:].astype("f8"), place.reshape(-1)[corners].reshape(-1, 3)


class Prop:
    """The parts of a downloaded model, written once as a file the street places many times, with `share` of
    its triangles."""

    def __init__(self, downloads: Path, name: str, parts: dict[str, list[str]], scale: float = 1.0, share: float = 1.0):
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
                points, normals, st = (np.concatenate([p[i] for p in pieces]) for i in range(3))
                faces = np.concatenate([p[3].astype("i8") + o for p, o in zip(pieces, offsets)]).reshape(-1, 3)
                if share < 1.0:
                    points, normals, st, faces = fewer_triangles(points, normals, st, faces, share)
                mesh(stage, f"/Prop/Mesh{number}", points, faces, st, f"/Prop/Looks/Material{number}", normals)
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
        self.points, self.faces, self.st, self.smooth, self.size = [], [], [], [], per_picture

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
                self.smooth.append(len(self.faces))
                self.faces.append([start + i * sides + j, start + i * sides + k, start + (i + 1) * sides + k, start + (i + 1) * sides + j])
        return self

    def loft(self, rings, sides=20, closed=True):
        """A smooth body through `rings`, each its center, how far it reaches across and ahead, and how square
        it is, 2 for an ellipse; or a third way it is turned, in degrees about X."""
        start = len(self.points)
        for index, (center, across, ahead, *more) in enumerate(rings):
            power = more[0] if more else 2.0
            tilt = math.radians(more[1]) if len(more) > 1 else 0.0
            for j in range(sides):
                t = 2 * math.pi * j / sides
                x = across * math.copysign(abs(math.cos(t)) ** (2 / power), math.cos(t))
                z = ahead * math.copysign(abs(math.sin(t)) ** (2 / power), math.sin(t))
                self.points.append(np.array([center[0] + x, center[1] - z * math.sin(tilt), center[2] + z * math.cos(tilt)], "f8"))
                self.st.append((j / sides * 4, index / 4))
        for i in range(len(rings) - 1):
            for j in range(sides):
                k = (j + 1) % sides
                a, b = start + i * sides, start + (i + 1) * sides
                self.smooth.append(len(self.faces))
                self.faces.append([a + j, b + j, b + k, a + k])
        if closed:
            for ring in (0, len(rings) - 1):
                first = start + ring * sides
                for j in range(1, sides // 2):
                    self.faces.append([first + j - 1, first + j, first + sides - 1 - j, first + sides - j] if ring else
                                      [first + sides - j, first + sides - 1 - j, first + j, first + j - 1])
        return self

    def moved(self, at=(0.0, 0.0, 0.0), turn=(0.0, 0.0, 0.0)):
        """Turns what is held by `turn`, degrees about X, then Y, then Z, then moves it by `at`."""
        x, y, z = map(math.radians, turn)
        cx, sx, cy, sy, cz, sz = math.cos(x), math.sin(x), math.cos(y), math.sin(y), math.cos(z), math.sin(z)
        m = np.array([[cz, -sz, 0], [sz, cz, 0], [0, 0, 1]]) @ np.array([[cy, 0, sy], [0, 1, 0], [-sy, 0, cy]]) @ np.array([[1, 0, 0], [0, cx, -sx], [0, sx, cx]])
        self.points = [m @ p + np.asarray(at) for p in self.points]
        return self

    def add(self, other):
        start = len(self.points)
        self.smooth += [len(self.faces) + i for i in other.smooth]
        self.points += other.points
        self.st += other.st
        self.faces += [[i + start for i in face] for face in other.faces]
        return self

    def write(self, stage, path, look):
        if not self.faces:
            return
        normals = None
        if self.smooth:
            # Each point faces the mean way of the smooth faces around it; one of flat faces alone, theirs.
            points, faces = np.asarray(self.points), np.asarray(self.faces)
            flat = np.cross(points[faces[:, 2]] - points[faces[:, 0]], points[faces[:, 3]] - points[faces[:, 1]])
            normals = np.zeros_like(points)
            np.add.at(normals, faces[self.smooth].reshape(-1), np.repeat(flat[self.smooth], 4, 0))
            alone = np.linalg.norm(normals, axis=1) < 1e-12
            every = np.zeros_like(points)
            np.add.at(every, faces.reshape(-1), np.repeat(flat, 4, 0))
            normals[alone] = every[alone]
            normals /= np.maximum(np.linalg.norm(normals, axis=1, keepdims=True), 1e-12)
        mesh(stage, path, self.points, self.faces, self.st, look, normals)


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


def wet_ground(downloads: Path, name: str, source: str, wide: float, long: float, per_meter: int, picture_meters: float, wetness: float, seed: int, cells=2.2, paint=None, hollows=None):
    """The pictures of rained-on ground `wide` by `long` meters: water stands in the low places, still and
    dark, and the rest is damp. Rows run away from the camera. `hollows` says how much lower than its own
    unevenness the ground lies at each place."""
    shape = (round(long * per_meter), round(wide * per_meter))
    color = tiled(downloads / "t" / f"{source}_Diffuse.jpg", shape, picture_meters * per_meter)
    rough = tiled(downloads / "t" / f"{source}_Rough.jpg", shape, picture_meters * per_meter, gray=True)
    normal = tiled(downloads / "t" / f"{source}_nor_gl.jpg", shape, picture_meters * per_meter)
    if paint is not None:
        color = paint(color, per_meter)
    low = noise(shape, cells, seed, 6)
    low = (low - low.mean()) / low.std()
    if hollows is not None:
        low = low - hollows(shape, per_meter)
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


# --------------------------------------------------------------------------- the street


class Street:
    def __init__(self, downloads: Path):
        self.downloads = downloads
        self.stage = Usd.Stage.CreateInMemory()
        UsdGeom.SetStageUpAxis(self.stage, "Y")
        UsdGeom.SetStageMetersPerUnit(self.stage, 1.0)
        root = UsdGeom.Xform.Define(self.stage, "/Street")
        self.stage.SetDefaultPrim(root.GetPrim())
        UsdGeom.Scope.Define(self.stage, "/Street/Looks")
        for group in ("Ground", "Built", "Signs", "Neon", "Lanterns", "Props", "Moving", "Lights"):
            UsdGeom.Xform.Define(self.stage, f"/Street/{group}")
        self.stage.SetMetadata("documentation", "A street at night after rain, lit by its signs, for Tatolab's neon-street example.")
        self.counts: dict[str, int] = {}
        self.pieces: dict[str, Pieces] = {}
        self.looks: dict[str, tuple] = {}

    def number(self, name):
        self.counts[name] = self.counts.get(name, -1) + 1
        return f"{name}{self.counts[name]}"

    def look(self, name, *args, **kw):
        self.looks[name] = (args, kw)
        material(self.stage, f"/Street/Looks/{name}", *args, **kw)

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
        path = f"/Street/Props/{self.number(part[0].upper() + part[1:])}"
        it = UsdGeom.Xform.Define(self.stage, path)
        it.GetPrim().GetReferences().AddReference(f"./props/{name}/{part}.usdc")
        it.GetPrim().SetInstanceable(True)
        it.AddTranslateOp().Set(Gf.Vec3d(*at))
        it.AddRotateXYZOp().Set(Gf.Vec3f(tilt[0], turn, tilt[1]))
        scale = scale if isinstance(scale, tuple) else (scale,) * 3
        if scale != (1.0,) * 3:
            it.AddScaleOp().Set(Gf.Vec3f(*scale))

    def shape(self, name, parts, skeleton=None):
        """Writes `parts`, pieces by the look each has, once as a file placed many times, with what `skeleton`
        writes beside them where they bend."""
        folder = HERE / "props" / "made"
        folder.mkdir(parents=True, exist_ok=True)
        stage = Usd.Stage.CreateNew(str(folder / f"{name}.usdc"))
        UsdGeom.SetStageUpAxis(stage, "Y")
        UsdGeom.SetStageMetersPerUnit(stage, 1.0)
        stage.SetDefaultPrim(stage.DefinePrim("/Prop", "SkelRoot" if skeleton else "Xform"))
        UsdGeom.Scope.Define(stage, "/Prop/Looks")

        def from_the_file(value):
            if isinstance(value, tuple):
                return tuple(map(from_the_file, value))
            return value.replace("./textures/", "../../textures/") if isinstance(value, str) else value

        for look, pieces in parts.items():
            args, kw = self.looks[look]
            material(stage, f"/Prop/Looks/{look}", *map(from_the_file, args), **{k: from_the_file(v) for k, v in kw.items()})
            pieces.write(stage, f"/Prop/{look}", f"/Prop/Looks/{look}")
        if skeleton:
            skeleton(stage)
        stage.GetRootLayer().Save()

    def moving(self, path, shape=None, at=(0.0, 0.0, 0.0), turn=(0.0, 0.0, 0.0), places=None, turns=None):
        """An object at `at` turned by `turn` that goes through `places` and `turns`, each by its time code."""
        it = UsdGeom.Xform.Define(self.stage, f"/Street/Moving/{path}")
        if shape is not None:
            it.GetPrim().GetReferences().AddReference(f"./props/made/{shape}.usdc")
            it.GetPrim().SetInstanceable(True)
        place, spun = it.AddTranslateOp(), it.AddRotateXYZOp()
        place.Set(Gf.Vec3d(*map(float, at)))
        spun.Set(Gf.Vec3f(*map(float, turn)))
        for op, kind, held in ((place, Gf.Vec3d, places), (spun, Gf.Vec3f, turns)):
            for code, value in (held or {}).items():
                op.Set(kind(*map(float, value)), code)

    def sized(self, path, size, sizes=None):
        """Scale the object at `path` by `size`, and by `sizes`, each by its time code."""
        scaled = UsdGeom.Xformable(self.stage.GetPrimAtPath(f"/Street/Moving/{path}")).AddScaleOp()
        scaled.Set(Gf.Vec3f(size, size, size))
        for code, now in (sizes or {}).items():
            scaled.Set(Gf.Vec3f(now, now, now), code)

    def rect_light(self, name, center, wide, high, facing, color, radiance, mirrored=True):
        """A light of the size of a glowing face, just ahead of it, facing along `facing` in degrees about Y. What
        is wet shows no shine of one that is not `mirrored`."""
        it = UsdLux.RectLight.Define(self.stage, f"/Street/Lights/{self.number(name)}")
        it.CreateWidthAttr(wide)
        it.CreateHeightAttr(high)
        it.CreateNormalizeAttr(False)
        it.CreateIntensityAttr(2.4 * radiance)
        it.CreateColorAttr(Gf.Vec3f(*color))
        if not mirrored:
            it.CreateSpecularAttr(0.0)
        it.AddTranslateOp().Set(Gf.Vec3d(*center))
        it.AddRotateXYZOp().Set(Gf.Vec3f(0, facing, 0))

    def wall_washer(self, side, y, z, long, color, radiance, tilt=38.0, out=1.0):
        """A long lamp held out from a wall, throwing color up the wall above it."""
        wall = LEFT if side < 0 else RIGHT
        x = wall - side * out
        metal = self.of("Metal")
        metal.box((x - 0.07, y - 0.1, z - long / 2 - 0.03), (x + 0.07, y - 0.02, z + long / 2 + 0.03))
        for end in (-0.4, 0.4):
            inner, outer = sorted((wall, x))
            metal.box((inner, y - 0.08, z + end * long - 0.02), (outer, y - 0.04, z + end * long + 0.02))
        it = UsdLux.RectLight.Define(self.stage, f"/Street/Lights/{self.number('WallWasher')}")
        it.CreateWidthAttr(long)
        it.CreateHeightAttr(0.2)
        it.CreateNormalizeAttr(False)
        it.CreateIntensityAttr(2.4 * radiance)
        it.CreateColorAttr(Gf.Vec3f(*color))
        it.AddTranslateOp().Set(Gf.Vec3d(x, y, z))
        it.AddRotateXYZOp().Set(Gf.Vec3f(tilt, -90 * side, 0))

    def lit_face(self, name, look, center, wide, high, turn, color, radiance, light=True):
        """A glowing face whose front, seen from ahead, faces the way -Z turned `turn` degrees about Y does, and
        the light it gives."""
        a = math.radians(turn)
        front = np.array([-math.sin(a), 0, -math.cos(a)])
        # Right as whoever looks at the face sees it.
        right = np.cross(front, [0, 1, 0]) * -1.0
        up, c = np.array([0, 1.0, 0]), np.asarray(center, "f8")
        corners = [c - right * wide / 2 - up * high / 2, c + right * wide / 2 - up * high / 2, c + right * wide / 2 + up * high / 2, c - right * wide / 2 + up * high / 2]
        mesh(self.stage, f"/Street/Signs/{self.number(name)}", corners, [[0, 1, 2, 3]], [(0, 0), (1, 0), (1, 1), (0, 1)], f"/Street/Looks/{look}")
        if light:
            self.rect_light(name, c + front * 0.012, wide, high, turn, color, radiance)

    def hanging_sign(self, look, side, y, z, wide, high, color, radiance, deep=0.16, out=0.12, back=True, light=True):
        """A box sign standing out from a wall, lit on both faces, the near one toward the camera."""
        wall = LEFT if side < 0 else RIGHT
        x = wall - side * (out + wide / 2)
        self.of("Metal").box((x - wide / 2 - 0.03, y - high / 2 - 0.03, z - deep / 2), (x + wide / 2 + 0.03, y + high / 2 + 0.03, z + deep / 2))
        for bar in (0.3, -0.3):
            inner, outer = sorted((wall, x))
            self.of("Metal").box((inner, y + bar * high - 0.02, z - 0.02), (outer, y + bar * high + 0.02, z + 0.02))
        self.lit_face(look, look, (x, y, z + deep / 2 + 0.004), wide, high, 180, color, radiance, light=light)
        if back:
            self.lit_face(look, look, (x, y, z - deep / 2 - 0.004), wide, high, 0, color, radiance, light=False)

    def wall_sign(self, look, side, y, z, long, high, color, radiance, deep=0.12, light=True):
        """A box sign flat on a wall."""
        wall = LEFT if side < 0 else RIGHT
        x = wall - side * deep
        low, high_x = sorted((wall, x))
        self.of("Metal").box((low, y - high / 2 - 0.03, z - long / 2 - 0.03), (high_x, y + high / 2 + 0.03, z + long / 2 + 0.03))
        self.lit_face(look, look, (x - side * 0.004, y, z), long, high, 90 if side > 0 else -90, color, radiance, light=light)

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
        pieces.write(self.stage, f"/Street/Neon/{name}", f"/Street/Looks/{name}")

    def write(self):
        for look, pieces in self.pieces.items():
            pieces.write(self.stage, f"/Street/Built/{look}", f"/Street/Looks/{look}")
        out = Usd.Stage.CreateNew(str(HERE / "neon_street.usda"))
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
    """The lines of `text`, `high` tall, each point put in the street by `place(across, up)`."""
    unit, lines, x = high / 6, [], 0.0
    for letter in text:
        for stroke in LETTERS.get(letter, []):
            lines.append(rounded([place((x + a) * unit, b * unit) for a, b in stroke], unit * 0.7))
        x += 5.6
    return lines
