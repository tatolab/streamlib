# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Render a reference-suite scene's reference pictures in Blender, headless.

Scene Render is graded against these pictures. Run it with Blender 5.2:

    blender -b --factory-startup --python scripts/render_reference_pictures.py -- OUT_DIR \
        [--scene NAME] [--engine cycles|eevee]

NAME is a scene of `scripts/render_reference_suite.json`, the virtual set by default. A scene
other than the virtual set is first fetched and wrapped with
`cargo xtask render-score-fetch-scene NAME`, and this script opens that wrapper.

It imports the scene and puts back what Blender's USD import leaves out: the dome light, as a
world showing the same HDRI at the dome's intensity, the cone of each `SphereLight` the scene
shapes into a spot, the power each `RectLight` and `DiskLight` sends from its face, the light and
the width of each `DistantLight`, and the color space each image's color is read in. The
virtual set's glowing surfaces show but light nothing, as in Scene Render: the rect lights in
front of its LED strips and screen light it. It then renders every shot in Cycles and in EEVEE at
every size in `RESOLUTIONS`, with the Khronos PBR Neutral view transform Scene Render tone maps
with, or with `--view aces` through the ACES 2.0 view of OCIO's ACES studio config, the view
an Output transform takes Scene Render's scene-linear picture to a display through: each picture
is rendered scene-linear into OpenEXR, and OCIO, from the same config, writes the PNG. For the virtual set it also renders a mask of the presenter's card for each shot and size:
white where the card shows, black elsewhere. The set is rendered without the presenter, so a
grader leaves the mask's white out of its score.

`OUT_DIR/reference.json` records Blender's version, the scene's and this script's SHA-256, every
render setting and every picture with its SHA-256.
"""

import argparse
import hashlib
import json
import math
import struct
import sys
import time
import zlib
from pathlib import Path

import bpy
import numpy
import PyOpenColorIO as OCIO
from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux, UsdShade

SCRIPTS = Path(__file__).resolve().parent
# Blender runs this file without putting its folder on the path.
sys.path.insert(0, str(SCRIPTS))
from render_reference_picture_colors import read_the_colors_in_their_own_space  # noqa: E402

#: What renders the pictures, whose SHA-256 is recorded over the two together.
SCRIPT_FILES = (Path(__file__).resolve(), SCRIPTS / "render_reference_picture_colors.py")
REPOSITORY = SCRIPTS.parent
SUITE = REPOSITORY / "scripts" / "render_reference_suite.json"
FETCHED_SCENES = REPOSITORY / "target" / "reference-scenes"
VIRTUAL_SET = "virtual-set"

CAMERA_PRIM = "/Set/Shot"
CARD_PRIM = "/Set/Presenter"

#: The card is as wide as its video: the example's webcam is capped at 1280x720.
CARD_VIDEO_ASPECT = 1280 / 720

#: Each of the virtual set's shots is the scene's camera, moved by the `overrides` a Scene node
#: takes to frame it. `None` keeps the camera where the scene puts it. Every other scene's shots
#: are in the suite.
VIRTUAL_SET_SHOTS = {
    "default": None,
    "close": {"translate": (0.05, 1.5, 2.3), "rotateXYZ": (-5.0, 1.0, 0.0)},
}

RESOLUTIONS = ((1280, 720), (1920, 1080))

#: A short clip of the virtual set for a grader to capture with the camera moving, which a still cannot show
#: shimmer, ghosting or a stutter in: the camera trucks from left of the default shot to its
#: right, turning to keep the desk in the middle, eased in and out. Its path goes in
#: reference.json for the capture to follow; `--clip` also renders it in EEVEE, with a mask per
#: frame, at `CLIP_RESOLUTION`. Frame `f` of `fps * seconds` is at
#: `start + (end - start) * t * t * (3 - 2 * t)` with `t = f / (fps * seconds)`, translate and
#: rotateXYZ alike.
CLIP = {
    "frames_per_second": 60,
    "seconds": 4,
    "start": {"translate": (-0.4, 1.95, 4.4), "rotateXYZ": (-9.0, -5.2, 0.0)},
    "end": {"translate": (0.8, 1.95, 4.4), "rotateXYZ": (-9.0, 10.3, 0.0)},
    "easing": "smoothstep: t * t * (3 - 2 * t), t = frame / (frames_per_second * seconds)",
}

CLIP_RESOLUTION = (1280, 720)

VIEW_TRANSFORM = "Khronos PBR Neutral"

#: With `--view aces`: the config, display and view an Output transform takes Scene Render's
#: scene-linear picture to a display with, and the color space Blender renders light in. The
#: runtime pins the same config at v5.0.0, whose ACES 2.0 view writes the same values; Blender's
#: OCIO carries it up to v4.0.0.
OCIO_CONFIG = "ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5"
OCIO_DISPLAY = "sRGB - Display"
OCIO_VIEW = "ACES 2.0 - SDR 100 nits (Rec.709)"
SCENE_LINEAR = "Linear Rec.709 (sRGB)"

CYCLES_SAMPLES = 1024
#: Cycles' samples with `--draft`, which renders only its default shot at the smaller size.
CYCLES_DRAFT_SAMPLES = 128
EEVEE_SAMPLES = 64

#: Blender's equirectangular lookup puts an image's center column at +X of its Z-up world and
#: its left quarter at +Y. UsdLux maps a dome's latlong image as OpenEXR does: the center column
#: at +Z of the Y-up stage and the left quarter at +X, which the import turns into -Y and +X.
#: The Mapping node turns the vector the image is looked up by, so the world turns the other way:
#: a quarter turn anticlockwise about Z of the lookup lines the two up.
DOME_TO_BLENDER_WORLD_ROTATION_Z_DEGREES = 90.0


class SceneToRender:
    """One suite scene as this script renders it: its USD, its shots by name, and for the
    virtual set its presenter card, its moving clip and its glowing surfaces that light nothing."""

    def __init__(self, name):
        suite = json.loads(SUITE.read_text())
        entry = next((scene for scene in suite["scenes"] if scene["name"] == name), None)
        if entry is None:
            names = [scene["name"] for scene in suite["scenes"]]
            raise SystemExit(f"the suite has no scene {name!r}; it has {names}")
        self.name = name
        self.credit = entry["credit"]
        if name == VIRTUAL_SET:
            self.usd = REPOSITORY / entry["scene"]
            self.shots = VIRTUAL_SET_SHOTS
            self.card_prim = CARD_PRIM
            self.clip = CLIP
            self.glowing_surfaces_light_nothing = True
        else:
            self.usd = FETCHED_SCENES / name / f"{name}.usda"
            if not self.usd.is_file():
                raise SystemExit(
                    f"{self.usd} is missing: fetch it with `cargo xtask render-score-fetch-scene "
                    f"{name}`"
                )
            self.shots = {
                shot["name"]: {
                    key: tuple(shot[key]) if isinstance(shot[key], list) else shot[key]
                    for key in ("translate", "rotateXYZ", "focalLength")
                    if key in shot
                }
                for shot in entry["shots"]
            }
            self.card_prim = None
            self.clip = None
            self.glowing_surfaces_light_nothing = False


def shot_overrides(pose):
    """The `overrides` layer a Scene node takes to frame the shot `pose`, or `None` for none."""
    if pose is None:
        return None
    translate = ", ".join(f"{value:g}" for value in pose["translate"])
    rotate = ", ".join(f"{value:g}" for value in pose["rotateXYZ"])
    lens = f"        float focalLength = {pose['focalLength']:g}\n" if "focalLength" in pose else ""
    return (
        '#usda 1.0\n\nover "Set"\n{\n    over "Shot"\n    {\n'
        f"{lens}"
        f"        double3 xformOp:translate = ({translate})\n"
        f"        float3 xformOp:rotateXYZ = ({rotate})\n"
        "    }\n}\n"
    )


def imported_objects_of(stage, prims):
    """The object Blender's import made of each prim in `prims`, by the prim's name, leaving out
    a prim whose name another prim of the stage shares: the import renames all but one of those,
    so the name no longer says which is which."""
    names = {}
    for prim in stage.Traverse():
        names[prim.GetName()] = names.get(prim.GetName(), 0) + 1
    found, ambiguous = [], []
    for prim in prims:
        blender_object = bpy.data.objects.get(prim.GetName())
        if names[prim.GetName()] == 1 and blender_object is not None:
            found.append((prim, blender_object))
        else:
            ambiguous.append(str(prim.GetPath()))
    return found, ambiguous


def sha256_of(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def sha256_of_the_script():
    return hashlib.sha256(b"".join(path.read_bytes() for path in SCRIPT_FILES)).hexdigest()


def import_the_set(usd):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.wm.usd_import(
        filepath=str(usd), import_lights=True, light_intensity_scale=1.0, scale=1.0
    )


def the_set_root():
    """The object the import puts the stage's default prim on: its frame is the stage's, Y up."""
    return bpy.data.objects["Set"]


def dome_picture(dome):
    """The path of the latlong picture `dome` shows, or `None` for a dome Scene Render finds none
    on: one that names no picture, whose picture is missing, or that lays it out another way."""
    texture = dome.GetTextureFileAttr().Get()
    if texture is None or not texture.resolvedPath:
        return None
    if dome.GetTextureFormatAttr().Get() not in (None, "automatic", "latlong"):
        return None
    return Path(texture.resolvedPath)


def dome_scene_render_shows(stage):
    """The dome light Scene Render shows and reflects, the first visible one with a picture, or
    the first visible one where none has a picture; and the visible domes it is picked over."""
    domes = [
        UsdLux.DomeLight(prim)
        for prim in stage.Traverse()
        if prim.IsA(UsdLux.DomeLight)
        and UsdGeom.Imageable(prim).ComputeVisibility() != UsdGeom.Tokens.invisible
    ]
    if not domes:
        return None, []
    shown = next((dome for dome in domes if dome_picture(dome)), domes[0])
    return shown, [dome for dome in domes if dome.GetPath() != shown.GetPath()]


def light_the_world_from_the_dome(stage, notes):
    dome, left_out = dome_scene_render_shows(stage)
    if dome is None:
        world = bpy.data.worlds.new("NoEnvironment")
        world.color = (0.0, 0.0, 0.0)
        bpy.context.scene.world = world
        notes.append("the scene has no visible DomeLight, so the world is black")
        return None
    if left_out:
        notes.append(
            f"the scene has {len(left_out) + 1} DomeLights and Blender one world: the world is "
            f"{dome.GetPath()}, the one Scene Render shows, and "
            f"{[str(other.GetPath()) for other in left_out]} are left out"
        )
    intensity = dome.GetIntensityAttr().Get() * 2.0 ** (dome.GetExposureAttr().Get() or 0.0)
    color = tuple(dome.GetColorAttr().Get())
    texture_path = dome_picture(dome)
    if texture_path is None:
        world = bpy.data.worlds.new("Environment")
        world.use_nodes = True
        background = world.node_tree.nodes["Background"]
        background.inputs["Color"].default_value = (*color, 1.0)
        background.inputs["Strength"].default_value = intensity
        bpy.context.scene.world = world
        notes.append(
            f"{dome.GetPath()} shows no picture, so the world is its color {color} at "
            f"strength {intensity:g}"
        )
        return {"prim": str(dome.GetPath()), "strength": intensity, "color": color}

    world = bpy.data.worlds.new("Environment")
    world.use_nodes = True
    nodes, links = world.node_tree.nodes, world.node_tree.links
    background = nodes["Background"]
    coordinates = nodes.new("ShaderNodeTexCoord")
    mapping = nodes.new("ShaderNodeMapping")
    mapping.inputs["Rotation"].default_value = (
        0.0,
        0.0,
        math.radians(DOME_TO_BLENDER_WORLD_ROTATION_Z_DEGREES),
    )
    environment = nodes.new("ShaderNodeTexEnvironment")
    environment.image = bpy.data.images.load(str(texture_path))
    tint = nodes.new("ShaderNodeMix")
    tint.data_type = "RGBA"
    tint.blend_type = "MULTIPLY"
    tint.inputs["Factor"].default_value = 1.0
    tint.inputs["B"].default_value = (*color, 1.0)
    links.new(coordinates.outputs["Generated"], mapping.inputs["Vector"])
    links.new(mapping.outputs["Vector"], environment.inputs["Vector"])
    links.new(environment.outputs["Color"], tint.inputs["A"])
    links.new(tint.outputs["Result"], background.inputs["Color"])
    background.inputs["Strength"].default_value = intensity
    bpy.context.scene.world = world
    notes.append(
        f"{dome.GetPath()} is rebuilt as the world: {texture_path.name} at strength "
        f"{intensity:g}, tinted {color}, turned {DOME_TO_BLENDER_WORLD_ROTATION_Z_DEGREES:g} "
        "degrees about Z to UsdLux's orientation"
    )
    return {
        "prim": str(dome.GetPath()),
        "texture": texture_path.name,
        "texture_sha256": sha256_of(texture_path),
        "strength": intensity,
        "color": color,
        "rotation_z_degrees": DOME_TO_BLENDER_WORLD_ROTATION_Z_DEGREES,
    }


def radiance_of(prim):
    """What each point of the light `prim` sends every way, where it does not normalize its power, and
    the power it sends over pi where it does: its intensity times two to the power of its exposure."""
    light = UsdLux.LightAPI(prim)
    return (light.GetIntensityAttr().Get() or 0.0) * 2.0 ** (light.GetExposureAttr().Get() or 0.0)


def power_the_light(light, energy, normalize):
    """Give `light` its power in `energy` alone, which holds whatever its size where it `normalize`s."""
    light.energy = energy
    light.normalize = normalize
    light.exposure = 0.0


def area_of_a_round_light(prim, light_object):
    """The surface area the `SphereLight` or `CylinderLight` `prim` shines from, a cylinder's sides
    alone, and its radius, both measured in the world, as a scene scaled into meters scales them."""
    scale = light_object.matrix_world.to_scale()
    if prim.IsA(UsdLux.SphereLight):
        sphere = UsdLux.SphereLight(prim)
        if sphere.GetTreatAsPointAttr().Get():
            return 0.0, 0.0
        radius = sphere.GetRadiusAttr().Get() * abs(scale.x * scale.y * scale.z) ** (1.0 / 3.0)
        return 4.0 * math.pi * radius**2, radius
    cylinder = UsdLux.CylinderLight(prim)
    # It lies along its own X.
    radius = cylinder.GetRadiusAttr().Get() * abs(scale.y * scale.z) ** 0.5
    return 2.0 * math.pi * radius * cylinder.GetLengthAttr().Get() * abs(scale.x), radius


def power_the_round_lights(stage, notes):
    """Give each `SphereLight` and `CylinderLight` its radius in the world and the power its radiance
    sends from its surface: pi times it times its area, or pi times its intensity where it normalizes
    its power or has no size. Blender scales no point or spot light's radius with its object, so one in
    a scene scaled into meters shone from a surface as many times too large. A `SphereLight` with a
    cone is a spot of size twice the cone angle and blend the cone softness: Blender's import makes a
    point light of one whose cone is authored without `ShapingAPI` applied. A `CylinderLight`, which
    Blender has none of, is a sphere of its radius sending the same power."""
    round_lights = [
        prim for prim in stage.Traverse() if prim.IsA(UsdLux.SphereLight) or prim.IsA(UsdLux.CylinderLight)
    ]
    rebuilt, cylinders = [], []
    found, ambiguous = imported_objects_of(stage, round_lights)
    for prim, light_object in found:
        shaping = UsdLux.ShapingAPI(prim)
        angle = shaping.GetShapingConeAngleAttr().Get() or 180.0
        imported = light_object.data
        if imported.type not in ("POINT", "SPOT"):
            raise SystemExit(f"{prim.GetPath()} imported as a {imported.type} light")
        if angle < 180.0 and imported.type == "POINT":
            spot = bpy.data.lights.new(f"{prim.GetName()}Spot", "SPOT")
            spot.color = imported.color
            light_object.data = spot
            rebuilt.append(str(prim.GetPath()))
        light = light_object.data
        if angle < 180.0:
            light.spot_size = math.radians(2.0 * angle)
            light.spot_blend = shaping.GetShapingConeSoftnessAttr().Get() or 0.0
        area, light.shadow_soft_size = area_of_a_round_light(prim, light_object)
        normalizes = UsdLux.LightAPI(prim).GetNormalizeAttr().Get() or area <= 0.0
        power_the_light(light, math.pi * radiance_of(prim) * (1.0 if normalizes else area), normalize=True)
        if prim.IsA(UsdLux.CylinderLight):
            cylinders.append(str(prim.GetPath()))
    notes.append(
        "each SphereLight has its radius in the world and the power pi times its radiance times its "
        "area, or pi times its intensity where it normalizes, and with shaping:cone:angle is a spot of "
        f"size twice the cone angle and blend the cone softness: {len(found) - len(cylinders)} lights"
        + (f"; rebuilt from the point light the import made of {rebuilt}" if rebuilt else "")
        + (f"; CylinderLights drawn as spheres of their radius sending their power: {cylinders}" if cylinders else "")
        + (f"; left as imported, their names shared: {ambiguous}" if ambiguous else "")
    )


def power_the_area_lights(stage, notes):
    """Give each `RectLight` and `DiskLight` its radiance: its intensity times two to the power of its
    exposure, over its area in the world where it normalizes its power. A Blender area light that does
    not normalize its own sends its energy over pi from each point of it, whatever its size."""
    area_lights = [
        prim for prim in stage.Traverse() if prim.IsA(UsdLux.RectLight) or prim.IsA(UsdLux.DiskLight)
    ]
    found, ambiguous = imported_objects_of(stage, area_lights)
    for prim, light_object in found:
        if light_object.data.type != "AREA":
            raise SystemExit(f"{prim.GetPath()} imported as a {light_object.data.type} light")
        radiance = radiance_of(prim)
        if UsdLux.LightAPI(prim).GetNormalizeAttr().Get():
            if prim.IsA(UsdLux.RectLight):
                rect = UsdLux.RectLight(prim)
                area = rect.GetWidthAttr().Get() * rect.GetHeightAttr().Get()
            else:
                area = math.pi * UsdLux.DiskLight(prim).GetRadiusAttr().Get() ** 2
            world_scale = light_object.matrix_world.to_scale()
            radiance /= area * abs(world_scale.x * world_scale.y)
        power_the_light(light_object.data, math.pi * radiance, normalize=False)
    notes.append(
        "each RectLight and DiskLight sends its radiance from its face, its intensity over its area in "
        f"the world where it normalizes: {len(found)} lights"
        + (f"; left as imported, their names shared: {ambiguous}" if ambiguous else "")
    )


def irradiance_of_the_sun(prim):
    """What a surface facing the `DistantLight` `prim` is lit by, which is what a Blender sun's
    strength is: its intensity times two to the power of its exposure where it normalizes its power,
    and that radiance over the disk it is seen as where it does not."""
    light = UsdLux.LightAPI(prim)
    power = light.GetIntensityAttr().Get() * 2.0 ** (light.GetExposureAttr().Get() or 0.0)
    half_angle = math.radians(UsdLux.DistantLight(prim).GetAngleAttr().Get()) / 2.0
    if light.GetNormalizeAttr().Get() or half_angle <= 0.0:
        return power
    return power * math.pi * math.sin(half_angle) ** 2


def light_the_suns(stage, notes):
    """Give each `DistantLight` its irradiance as its strength, and the angle it authors, the width
    of its disk, which is what a Blender sun's angle is. The import gives four times the intensity,
    whether it normalizes or not, and twice the angle."""
    suns = [prim for prim in stage.Traverse() if prim.IsA(UsdLux.DistantLight)]
    lit = {}
    found, ambiguous = imported_objects_of(stage, suns)
    for prim, light_object in found:
        if light_object.data.type != "SUN":
            raise SystemExit(f"{prim.GetPath()} imported as a {light_object.data.type} light")
        light_object.data.energy = irradiance_of_the_sun(prim)
        light_object.data.angle = math.radians(UsdLux.DistantLight(prim).GetAngleAttr().Get())
        lit[str(prim.GetPath())] = round(light_object.data.energy, 4)
    if suns:
        notes.append(
            f"each DistantLight has its irradiance as its strength and its own angle: {lit}"
            + (f"; left as imported, their names shared: {ambiguous}" if ambiguous else "")
        )


def keep_the_glowing_surfaces_from_lighting(stage, notes):
    """Show each mesh whose material glows but let it light nothing: the camera sees it and it
    casts shadows, while diffuse, glossy, transmission and volume rays pass it by. Scene Render
    lights a scene from its lights alone, and the set puts a rect light in front of each glowing
    strip and its screen."""
    kept = []
    for prim in stage.Traverse():
        if not prim.IsA(UsdGeom.Mesh):
            continue
        material, _ = UsdShade.MaterialBindingAPI(prim).ComputeBoundMaterial()
        surface = material.ComputeSurfaceSource()[0] if material else None
        emissive = surface.GetInput("emissiveColor") if surface else None
        glow = emissive.Get() if emissive else None
        if glow is None or max(glow) <= 0.0:
            continue
        mesh_object = bpy.data.objects[prim.GetName()]
        mesh_object.visible_diffuse = False
        mesh_object.visible_glossy = False
        mesh_object.visible_transmission = False
        mesh_object.visible_volume_scatter = False
        kept.append(str(prim.GetPath()))
    notes.append(f"the glowing meshes {kept} show to the camera and cast shadows but light nothing")


def note_the_materialx_materials(stage, notes):
    """Name each material whose `mtlx` render context names a MaterialX document. Blender's
    MaterialX import is partial, so it renders the material's universal surface; the suite's
    MaterialX scene gives each one a Preview Surface reading the document's own images."""
    sourced = sorted(
        str(prim.GetPath())
        for prim in stage.Traverse()
        if prim.IsA(UsdShade.Material)
        and (surface := UsdShade.Material(prim).GetSurfaceOutput("mtlx"))
        and surface.HasConnectedSource()
    )
    if sourced:
        notes.append(
            "Blender renders the universal surface of each material with a MaterialX source, its "
            f"MaterialX import being partial: {sourced}"
        )


def dither_the_blended_surfaces(notes):
    """Draw every blended material dithered. The import blends each material whose opacity is
    connected, opaque or not, and EEVEE draws a blended surface in a pass of its own, unsorted
    against its neighbors and without shadows or indirect light: a hedge vanished behind the
    street. Dithered is depth-tested and lit like any surface; Cycles renders both alike."""
    dithered = sorted(
        material.name
        for material in bpy.data.materials
        if material.surface_render_method == "BLENDED"
    )
    for name in dithered:
        bpy.data.materials[name].surface_render_method = "DITHERED"
    notes.append(f"{len(dithered)} blended materials drawn dithered in EEVEE")


def the_lights_as_rendered():
    """Every light as Blender renders it, after the import and what is put back."""
    lights = {}
    for light_object in sorted(bpy.data.objects, key=lambda candidate: candidate.name):
        if light_object.type != "LIGHT":
            continue
        light = light_object.data
        record = {
            "type": light.type,
            # A light a few millimeters wide sends very little.
            "energy": float(f"{light.energy:.6g}"),
            "color": [round(channel, 4) for channel in light.color],
        }
        if light.type in ("POINT", "SPOT"):
            record["radius"] = float(f"{light.shadow_soft_size:.6g}")
        if light.type == "SPOT":
            record["spot_size_degrees"] = round(math.degrees(light.spot_size), 4)
            record["spot_blend"] = round(light.spot_blend, 4)
        if light.type == "AREA":
            record["shape"] = light.shape
            record["size"] = [round(light.size, 4), round(light.size_y, 4)]
        if light.type == "SUN":
            record["angle_degrees"] = round(math.degrees(light.angle), 4)
        lights[light_object.name] = record
    return lights


def add_the_card(stage, card_prim):
    """A plane where the presenter's card stands, as tall as the card and as wide as its video,
    shown only in the mask pass."""
    card = stage.GetPrimAtPath(card_prim)
    height = card.GetAttribute("height").Get()
    width = height * CARD_VIDEO_ASPECT
    # A `CameraCard` is no schema USD registers, so its transform is composed from each prim's
    # own xformOps up to the set rather than by UsdGeom's world transform, which skips it.
    to_set = Gf.Matrix4d(1.0)
    prim = card
    while prim.GetPath() != Sdf.Path("/Set"):
        to_set = to_set * UsdGeom.Xformable(prim).GetLocalTransformation()
        prim = prim.GetParent()
    corners = [
        to_set.Transform(Gf.Vec3d(x, y, 0.0))
        for x, y in ((-width / 2, 0.0), (width / 2, 0.0), (width / 2, height), (-width / 2, height))
    ]
    mesh = bpy.data.meshes.new("PresenterCard")
    mesh.from_pydata([tuple(corner) for corner in corners], [], [(0, 1, 2, 3)])
    plane = bpy.data.objects.new("PresenterCard", mesh)
    bpy.context.scene.collection.objects.link(plane)
    plane.parent = the_set_root()
    plane.hide_render = True
    return {"prim": card_prim, "height": height, "width": width, "video_aspect": CARD_VIDEO_ASPECT}


def frame_the_shot(camera_object, default_pose, pose):
    pose = pose or default_pose
    camera_object.location = pose["translate"]
    camera_object.rotation_mode = "XYZ"
    camera_object.rotation_euler = [math.radians(value) for value in pose["rotateXYZ"]]
    camera_object.data.lens = pose.get("focalLength", default_pose["focalLength"])


def clip_pose(clip, frame):
    """The camera's pose at `frame` of `clip`."""
    t = frame / (clip["frames_per_second"] * clip["seconds"])
    eased = t * t * (3.0 - 2.0 * t)
    start, end = clip["start"], clip["end"]
    return {
        part: tuple(a + (b - a) * eased for a, b in zip(start[part], end[part]))
        for part in ("translate", "rotateXYZ")
    }


def clip_frames(clip):
    """Every frame of `clip`, the last one at its end pose."""
    return range(clip["frames_per_second"] * clip["seconds"] + 1)


def camera_pose(stage):
    camera = stage.GetPrimAtPath(CAMERA_PRIM)
    return {
        "translate": tuple(camera.GetAttribute("xformOp:translate").Get()),
        "rotateXYZ": tuple(camera.GetAttribute("xformOp:rotateXYZ").Get()),
        "focalLength": UsdGeom.Camera(camera).GetFocalLengthAttr().Get(),
    }


def set_the_camera_lens(stage, camera_object):
    """The lens in millimeters: the import reads USD's apertures as tenths of a scene unit."""
    camera = UsdGeom.Camera(stage.GetPrimAtPath(CAMERA_PRIM))
    camera_object.data.lens = camera.GetFocalLengthAttr().Get()
    camera_object.data.sensor_fit = "HORIZONTAL"
    camera_object.data.sensor_width = camera.GetHorizontalApertureAttr().Get()
    camera_object.data.sensor_height = camera.GetVerticalApertureAttr().Get()
    near, far = camera.GetClippingRangeAttr().Get()
    camera_object.data.clip_start, camera_object.data.clip_end = near, far
    camera_object.data.dof.use_dof = False
    return {
        "focal_length_mm": camera_object.data.lens,
        "sensor_width_mm": camera_object.data.sensor_width,
        "sensor_height_mm": camera_object.data.sensor_height,
        "clipping_range": (near, far),
    }


def set_the_color_management(scene, through_ocio):
    """`through_ocio`: each picture rendered scene-linear into OpenEXR, for `through_the_ocio_view`
    to write its PNG."""
    scene.display_settings.display_device = "sRGB"
    scene.view_settings.view_transform = VIEW_TRANSFORM
    scene.view_settings.look = "None"
    scene.view_settings.exposure = 0.0
    scene.view_settings.gamma = 1.0
    scene.view_settings.use_curve_mapping = False
    scene.sequencer_colorspace_settings.name = "sRGB"
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode = "RGB"
    scene.render.image_settings.color_depth = "8"
    scene.render.image_settings.compression = 15
    scene.render.film_transparent = False
    scene.render.use_compositing = False
    scene.render.use_sequencer = False
    scene.render.dither_intensity = 0.0
    scene.render.filter_size = 1.5
    if through_ocio:
        scene.render.image_settings.file_format = "OPEN_EXR"
        scene.render.image_settings.color_depth = "32"
        scene.render.image_settings.exr_codec = "ZIP"
        return {
            "rendered": f"OpenEXR, 32-bit float, scene-linear {SCENE_LINEAR}",
            "ocio": {
                "config": OCIO_CONFIG,
                "ocio_version": OCIO.__version__,
                "source": SCENE_LINEAR,
                "display": OCIO_DISPLAY,
                "view": OCIO_VIEW,
            },
            "dither": 0.0,
            "file": "PNG, RGB, 8 bit, written by OCIO's display transform, rounded",
        }
    return {
        "display_device": "sRGB",
        "view_transform": VIEW_TRANSFORM,
        "look": "None",
        "exposure": 0.0,
        "gamma": 1.0,
        "dither": 0.0,
        "file": "PNG, RGB, 8 bit, sRGB",
    }


def written_png(path, rgb):
    """Write `rgb`, rows of 8-bit RGB from the top, into `path` as a PNG."""
    height, width, _ = rgb.shape
    rows = b"".join(b"\0" + rgb[row].tobytes() for row in range(height))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")
    )


def through_the_ocio_view(exr_path, png_path):
    """The scene-linear picture at `exr_path` taken to `OCIO_DISPLAY` through `OCIO_VIEW` of
    `OCIO_CONFIG` by OCIO, written as the PNG `png_path`; the OpenEXR file is let go."""
    image = bpy.data.images.load(str(exr_path))
    try:
        width, height = image.size
        light = numpy.empty(width * height * 4, dtype=numpy.float32)
        image.pixels.foreach_get(light)
    finally:
        bpy.data.images.remove(image)
    config = OCIO.Config.CreateFromFile(OCIO_CONFIG)
    transform = OCIO.DisplayViewTransform(src=SCENE_LINEAR, display=OCIO_DISPLAY, view=OCIO_VIEW)
    config.getProcessor(transform).getDefaultCPUProcessor().applyRGBA(light)
    # Blender's rows run up from the bottom.
    displayed = light.reshape(height, width, 4)[::-1, :, :3]
    written_png(png_path, numpy.round(numpy.clip(displayed, 0.0, 1.0) * 255.0).astype(numpy.uint8))
    exr_path.unlink()


def use_cycles(scene, samples):
    scene.render.engine = "CYCLES"
    preferences = bpy.context.preferences.addons["cycles"].preferences
    preferences.compute_device_type = "OPTIX"
    preferences.get_devices()
    devices = [device for device in preferences.devices if device.type == "OPTIX"]
    if not devices:
        raise SystemExit("no OptiX device: the reference is rendered on an NVIDIA GPU")
    for device in preferences.devices:
        device.use = device.type == "OPTIX"
    cycles = scene.cycles
    cycles.device = "GPU"
    cycles.samples = samples
    cycles.use_adaptive_sampling = False
    cycles.seed = 0
    cycles.use_animated_seed = False
    cycles.use_denoising = True
    cycles.denoiser = "OPTIX"
    cycles.denoising_input_passes = "RGB_ALBEDO_NORMAL"
    cycles.max_bounces = 12
    cycles.diffuse_bounces = 4
    cycles.glossy_bounces = 4
    cycles.transmission_bounces = 12
    cycles.transparent_max_bounces = 8
    cycles.sample_clamp_direct = 0.0
    cycles.sample_clamp_indirect = 10.0
    cycles.caustics_reflective = False
    cycles.caustics_refractive = False
    cycles.blur_glossy = 1.0
    return {
        "engine": "CYCLES",
        "device": "OptiX " + ", ".join(device.name for device in devices),
        "samples": cycles.samples,
        "adaptive_sampling": False,
        "seed": 0,
        "denoiser": "OPTIX, RGB + albedo + normal",
        "bounces": {"total": 12, "diffuse": 4, "glossy": 4, "transmission": 12, "transparent": 8},
        "clamp": {"direct": 0.0, "indirect": 10.0},
        "caustics": False,
        "filter_glossy": 1.0,
        "pixel_filter_width": scene.render.filter_size,
    }


def use_eevee(scene, samples):
    scene.render.engine = "BLENDER_EEVEE"
    eevee = scene.eevee
    eevee.taa_render_samples = samples
    eevee.use_shadows = True
    eevee.shadow_ray_count = 2
    eevee.shadow_step_count = 8
    eevee.use_raytracing = True
    eevee.ray_tracing_method = "SCREEN"
    eevee.ray_tracing_options.resolution_scale = "1"
    eevee.ray_tracing_options.use_denoise = True
    eevee.use_fast_gi = True
    eevee.fast_gi_method = "GLOBAL_ILLUMINATION"
    eevee.volumetric_tile_size = "8"
    return {
        "engine": "BLENDER_EEVEE",
        "samples": eevee.taa_render_samples,
        "shadows": {"rays": 2, "steps": 8},
        "raytracing": "screen, full resolution, denoised",
        "fast_gi": "global illumination",
        "pixel_filter_width": scene.render.filter_size,
    }


def use_the_mask_pass(scene):
    """Workbench, flat and without anti-aliasing: the card white, everything in front of it or
    around it black."""
    scene.render.engine = "BLENDER_WORKBENCH"
    # Written as PNG whatever the color pictures were rendered into.
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode = "RGB"
    scene.render.image_settings.color_depth = "8"
    shading = scene.display.shading
    shading.light = "FLAT"
    shading.color_type = "OBJECT"
    shading.show_shadows = False
    shading.show_cavity = False
    shading.show_object_outline = False
    shading.show_specular_highlight = False
    shading.show_xray = False
    shading.background_type = "WORLD"
    scene.display.render_aa = "OFF"
    scene.view_settings.view_transform = "Standard"
    for blender_object in scene.objects:
        blender_object.color = (0.0, 0.0, 0.0, 1.0)
    card = bpy.data.objects["PresenterCard"]
    card.color = (1.0, 1.0, 1.0, 1.0)
    card.hide_render = False
    mask_world = bpy.data.worlds.new("MaskBlack")
    mask_world.color = (0.0, 0.0, 0.0)
    scene.world = mask_world
    return {
        "engine": "BLENDER_WORKBENCH",
        "lighting": "flat",
        "anti_aliasing": "off",
        "view_transform": "Standard",
        "card": "white (255)",
        "everything else": "black (0)",
    }


def render(scene, width, height, path, through_ocio=False):
    """Render `path`; `through_ocio`, scene-linear first, then through the OCIO view."""
    scene.render.resolution_x, scene.render.resolution_y = width, height
    scene.render.resolution_percentage = 100
    rendered = path.with_suffix(".exr") if through_ocio else path
    scene.render.filepath = str(rendered)
    started = time.monotonic()
    bpy.ops.render.render(write_still=True)
    if through_ocio:
        through_the_ocio_view(rendered, path)
    return time.monotonic() - started


def refuse_an_earlier_record_of_another_render(earlier, to_render):
    """Stop before rendering when OUT_DIR's record is of another scene file, script or set of
    shots: one engine's pictures join another's only when both rendered the same thing."""
    differences = [
        what
        for what, then, now in (
            ("scene", earlier["scene"]["sha256"], sha256_of(to_render.usd)),
            ("script", earlier["script"]["sha256"], sha256_of_the_script()),
            ("shots", sorted(earlier["shots"]), sorted(to_render.shots)),
        )
        if then != now
    ]
    if differences:
        raise SystemExit(
            f"the reference.json already in OUT_DIR records another {', '.join(differences)}:"
            " render into an empty folder, or render every engine again"
        )


def main():
    parser = argparse.ArgumentParser(
        prog="render_reference_pictures.py",
        description="Render a reference-suite scene's reference pictures.",
    )
    parser.add_argument("out", type=Path, help="the folder the pictures and reference.json go in")
    parser.add_argument(
        "--scene",
        default=VIRTUAL_SET,
        help="the suite scene to render, the virtual set by default",
    )
    parser.add_argument(
        "--draft",
        action="store_true",
        help="only Cycles' default shot at 1280x720, at 128 samples: to light the set by",
    )
    parser.add_argument(
        "--clip",
        action="store_true",
        help="also render the virtual set's moving clip in EEVEE, with a mask per frame",
    )
    parser.add_argument(
        "--engine",
        choices=("cycles", "eevee"),
        help="render only this engine, adding its pictures to OUT_DIR/reference.json: a scene"
        " too big to hold in memory for both is rendered by one Blender per engine",
    )
    parser.add_argument(
        "--view",
        choices=("khronos-pbr-neutral", "aces"),
        default="khronos-pbr-neutral",
        help="the view the pictures are taken to the display through: Blender's Khronos PBR"
        " Neutral, or the ACES 2.0 view of OCIO's ACES studio config, written by OCIO",
    )
    parser.add_argument(
        "--not-rendered",
        nargs=2,
        action="append",
        default=[],
        metavar=("ENGINE", "REASON"),
        help="record why an engine's pictures are left out, when it cannot render the scene",
    )
    options = parser.parse_args(sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else [])
    if options.draft and options.engine == "eevee":
        parser.error("--draft renders Cycles alone, so it cannot go with --engine eevee")
    to_render = SceneToRender(options.scene)
    if options.clip and to_render.clip is None:
        raise SystemExit(f"{to_render.name} has no moving clip")
    out = options.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    record_path = out / "reference.json"
    earlier = None
    if options.engine and record_path.is_file():
        earlier = json.loads(record_path.read_text())
        refuse_an_earlier_record_of_another_render(earlier, to_render)
    engines_to_render = {
        "cycles": (use_cycles, CYCLES_SAMPLES),
        "eevee": (use_eevee, EEVEE_SAMPLES),
    }
    shots, resolutions = to_render.shots, RESOLUTIONS
    if options.draft:
        engines_to_render = {"cycles": (use_cycles, CYCLES_DRAFT_SAMPLES)}
        first_shot = next(iter(shots))
        shots, resolutions = {first_shot: shots[first_shot]}, RESOLUTIONS[:1]
    if options.engine:
        engines_to_render = {options.engine: engines_to_render[options.engine]}

    stage = Usd.Stage.Open(str(to_render.usd))
    import_the_set(to_render.usd)
    scene = bpy.context.scene
    notes = []
    dome = light_the_world_from_the_dome(stage, notes)
    power_the_round_lights(stage, notes)
    power_the_area_lights(stage, notes)
    light_the_suns(stage, notes)
    read_the_colors_in_their_own_space(stage, notes)
    if to_render.glowing_surfaces_light_nothing:
        keep_the_glowing_surfaces_from_lighting(stage, notes)
    note_the_materialx_materials(stage, notes)
    dither_the_blended_surfaces(notes)
    lights = the_lights_as_rendered()
    card = add_the_card(stage, to_render.card_prim) if to_render.card_prim else None
    camera_object = bpy.data.objects[Path(CAMERA_PRIM).name]
    scene.camera = camera_object
    lens = set_the_camera_lens(stage, camera_object)
    default_pose = camera_pose(stage)
    through_ocio = options.view == "aces"
    color = set_the_color_management(scene, through_ocio)
    scene.frame_set(1)

    engines = {}
    pictures = []
    for engine_name, (use_engine, samples) in engines_to_render.items():
        engines[engine_name] = use_engine(scene, samples)
        for shot_name, pose in shots.items():
            frame_the_shot(camera_object, default_pose, pose)
            for width, height in resolutions:
                name = f"{engine_name}-{shot_name}-{width}x{height}.png"
                seconds = render(scene, width, height, out / name, through_ocio)
                pictures.append(
                    {
                        "file": name,
                        "kind": engine_name,
                        "shot": shot_name,
                        "width": width,
                        "height": height,
                        "render_seconds": round(seconds, 2),
                        "sha256": sha256_of(out / name),
                    }
                )

    clip_width, clip_height = CLIP_RESOLUTION
    if options.clip:
        engines["eevee"] = use_eevee(scene, EEVEE_SAMPLES)
        for frame in clip_frames(to_render.clip):
            frame_the_shot(camera_object, default_pose, clip_pose(to_render.clip, frame))
            name = f"eevee-clip-{frame:04d}-{clip_width}x{clip_height}.png"
            seconds = render(scene, clip_width, clip_height, out / name, through_ocio)
            pictures.append(
                {
                    "file": name,
                    "kind": "eevee",
                    "shot": "clip",
                    "frame": frame,
                    "width": clip_width,
                    "height": clip_height,
                    "render_seconds": round(seconds, 2),
                    "sha256": sha256_of(out / name),
                }
            )

    mask = use_the_mask_pass(scene) if card else None
    if options.clip:
        for frame in clip_frames(to_render.clip):
            frame_the_shot(camera_object, default_pose, clip_pose(to_render.clip, frame))
            name = f"mask-clip-{frame:04d}-{clip_width}x{clip_height}.png"
            render(scene, clip_width, clip_height, out / name)
            pictures.append(
                {
                    "file": name,
                    "kind": "mask",
                    "shot": "clip",
                    "frame": frame,
                    "width": clip_width,
                    "height": clip_height,
                    "sha256": sha256_of(out / name),
                }
            )
    for shot_name, pose in shots.items() if card else ():
        frame_the_shot(camera_object, default_pose, pose)
        for width, height in resolutions:
            name = f"mask-{shot_name}-{width}x{height}.png"
            render(scene, width, height, out / name)
            pictures.append(
                {
                    "file": name,
                    "kind": "mask",
                    "shot": shot_name,
                    "width": width,
                    "height": height,
                    "sha256": sha256_of(out / name),
                }
            )

    record = {
        "blender": {
            "version": bpy.app.version_string,
            "build_hash": bpy.app.build_hash.decode(),
            "build_date": bpy.app.build_date.decode(),
            "usd": ".".join(str(part) for part in Usd.GetVersion()),
        },
        "suite_scene": {"name": to_render.name, "credit": to_render.credit},
        "scene": {
            "file": str(to_render.usd.relative_to(REPOSITORY)),
            "sha256": sha256_of(to_render.usd),
            "import": {"import_lights": True, "light_intensity_scale": 1.0, "scale": 1.0},
        },
        "script": {
            "file": str(SCRIPT_FILES[0].relative_to(REPOSITORY)),
            "hashed_with_it": [str(path.relative_to(REPOSITORY)) for path in SCRIPT_FILES[1:]],
            "sha256": sha256_of_the_script(),
        },
        "camera": {"prim": CAMERA_PRIM, **lens},
        "shots": {
            name: {"pose": pose or default_pose, "overrides": shot_overrides(pose)}
            for name, pose in shots.items()
        },
        "clip": to_render.clip,
        "presenter_card": card,
        "restored_after_import": {"dome": dome, "notes": notes},
        "lights": lights,
        "color_management": color,
        "engines": {**engines, **({"mask": mask} if mask else {})},
        **({"not_rendered": dict(options.not_rendered)} if options.not_rendered else {}),
        "pictures": pictures,
    }
    if earlier is not None:
        rendered_now = {picture["file"] for picture in pictures}
        record["engines"] = {**earlier["engines"], **record["engines"]}
        record["pictures"] = [
            picture for picture in earlier["pictures"] if picture["file"] not in rendered_now
        ] + pictures
        not_rendered = {
            engine: reason
            for engine, reason in {
                **earlier.get("not_rendered", {}),
                **dict(options.not_rendered),
            }.items()
            if engine not in record["engines"]
        }
        record.pop("not_rendered", None)
        if not_rendered:
            record["not_rendered"] = not_rendered
    record_path.write_text(json.dumps(record, indent=2) + "\n")


main()
