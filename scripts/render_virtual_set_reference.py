# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Render the virtual-set example's reference pictures in Blender, headless.

Scene Render is graded against these pictures. Run it with Blender 5.2:

    blender -b --factory-startup --python scripts/render_virtual_set_reference.py -- OUT_DIR

It imports `examples/virtual-set/scenes/virtual_set.usda` and puts back what Blender's USD import
leaves out: the dome light, as a world showing the same HDRI at the dome's intensity, the cone of
each `SphereLight` the scene shapes into a spot, and the power each `RectLight` and `DiskLight`
sends from its face. The set's glowing surfaces show but light nothing, as in Scene Render: the
rect lights in front of its LED strips and screen light it. It then renders every shot in `SHOTS`
in Cycles and in EEVEE at every size in `RESOLUTIONS`, with the Khronos PBR Neutral view
transform Scene Render tone maps with, and a mask of the presenter's card for each shot and size:
white where the card shows, black elsewhere. The set is rendered without the presenter, so a
grader leaves the mask's white out of its score.

`OUT_DIR/reference.json` records Blender's version, the scene's and this script's SHA-256, every
render setting and every picture with its SHA-256.
"""

import argparse
import hashlib
import json
import math
import sys
import time
from pathlib import Path

import bpy
from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux, UsdShade

REPOSITORY = Path(__file__).resolve().parents[1]
SET_USD = REPOSITORY / "examples" / "virtual-set" / "scenes" / "virtual_set.usda"

CAMERA_PRIM = "/Set/Shot"
CARD_PRIM = "/Set/Presenter"

#: The card is as wide as its video: the example's webcam is capped at 1280x720.
CARD_VIDEO_ASPECT = 1280 / 720

#: Each shot is the scene's camera, moved by the `overrides` a Scene node takes to frame it.
#: `None` keeps the camera where the scene puts it.
SHOTS = {
    "default": None,
    "close": {"translate": (0.05, 1.5, 2.3), "rotateXYZ": (-5.0, 1.0, 0.0)},
}

RESOLUTIONS = ((1280, 720), (1920, 1080))

#: A short clip for a grader to capture with the camera moving, which a still cannot show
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

CYCLES_SAMPLES = 1024
#: Cycles' samples with `--draft`, which renders only its default shot at the smaller size.
CYCLES_DRAFT_SAMPLES = 128
EEVEE_SAMPLES = 64

#: Blender's equirectangular lookup puts an image's centre column at -X of its Z-up world and
#: its left quarter at -Y. UsdLux maps a dome's latlong image as OpenEXR does: the centre column
#: at +Z of the Y-up stage and the left quarter at +X, which the import turns into -Y and +X.
#: A quarter turn clockwise about Z lines the two up.
DOME_TO_BLENDER_WORLD_ROTATION_Z_DEGREES = -90.0


def shot_overrides(pose):
    """The `overrides` layer a Scene node takes to frame the shot `pose`, or `None` for none."""
    if pose is None:
        return None
    translate = ", ".join(f"{value:g}" for value in pose["translate"])
    rotate = ", ".join(f"{value:g}" for value in pose["rotateXYZ"])
    return (
        '#usda 1.0\n\nover "Set"\n{\n    over "Shot"\n    {\n'
        f"        double3 xformOp:translate = ({translate})\n"
        f"        float3 xformOp:rotateXYZ = ({rotate})\n"
        "    }\n}\n"
    )


def sha256_of(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def import_the_set():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.wm.usd_import(
        filepath=str(SET_USD), import_lights=True, light_intensity_scale=1.0, scale=1.0
    )


def the_set_root():
    """The object the import puts the stage's default prim on: its frame is the stage's, Y up."""
    return bpy.data.objects["Set"]


def light_the_world_from_the_dome(stage, notes):
    domes = [prim for prim in stage.Traverse() if prim.IsA(UsdLux.DomeLight)]
    if len(domes) != 1:
        raise SystemExit(f"expected one DomeLight in {SET_USD}, found {len(domes)}")
    dome = UsdLux.DomeLight(domes[0])
    intensity = dome.GetIntensityAttr().Get() * 2.0 ** (dome.GetExposureAttr().Get() or 0.0)
    color = tuple(dome.GetColorAttr().Get())
    texture = dome.GetTextureFileAttr().Get()
    texture_path = Path(texture.resolvedPath)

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
        f"{domes[0].GetPath()} is rebuilt as the world: {texture_path.name} at strength "
        f"{intensity:g}, tinted {color}, turned {DOME_TO_BLENDER_WORLD_ROTATION_Z_DEGREES:g} "
        "degrees about Z to UsdLux's orientation"
    )
    return {
        "prim": str(domes[0].GetPath()),
        "texture": texture_path.name,
        "texture_sha256": sha256_of(texture_path),
        "strength": intensity,
        "color": color,
        "rotation_z_degrees": DOME_TO_BLENDER_WORLD_ROTATION_Z_DEGREES,
    }


def shape_the_spots(stage, notes):
    """Give each `SphereLight` with a cone the same cone as a spot: spot size twice the cone
    angle, blend the cone softness. Blender's import makes a point light of one whose cone is
    authored without `ShapingAPI` applied, and a spot of one with it; both end with the cone the
    scene authors."""
    rebuilt = []
    for prim in stage.Traverse():
        if not prim.IsA(UsdLux.SphereLight):
            continue
        shaping = UsdLux.ShapingAPI(prim)
        angle = shaping.GetShapingConeAngleAttr().Get()
        if angle is None or angle >= 180.0:
            continue
        softness = shaping.GetShapingConeSoftnessAttr().Get() or 0.0
        light_object = bpy.data.objects[prim.GetName()]
        imported = light_object.data
        if imported.type == "POINT":
            spot = bpy.data.lights.new(f"{prim.GetName()}Spot", "SPOT")
            spot.energy = imported.energy
            spot.color = imported.color
            spot.shadow_soft_size = imported.shadow_soft_size
            light_object.data = spot
            rebuilt.append(str(prim.GetPath()))
        elif imported.type != "SPOT":
            raise SystemExit(f"{prim.GetPath()} imported as a {imported.type} light")
        light_object.data.spot_size = math.radians(2.0 * angle)
        light_object.data.spot_blend = softness
    notes.append(
        "each SphereLight with shaping:cone:angle is a spot of size twice the cone angle and "
        "blend the cone softness, with the import's power and radius"
        + (f"; rebuilt from the point light the import made of {rebuilt}" if rebuilt else "")
    )


def power_the_area_lights(stage, notes):
    """Give each `RectLight` and `DiskLight` the power its radiance sends from its face. A USD
    light's radiance is its intensity times two to the power of its exposure, over its area where
    it normalizes its power; a Blender area light of power P sends P / (pi * A) from each point of
    its area A."""
    powered = []
    for prim in stage.Traverse():
        if prim.IsA(UsdLux.RectLight):
            rect = UsdLux.RectLight(prim)
            area = (rect.GetWidthAttr().Get() or 1.0) * (rect.GetHeightAttr().Get() or 1.0)
        elif prim.IsA(UsdLux.DiskLight):
            area = math.pi * (UsdLux.DiskLight(prim).GetRadiusAttr().Get() or 0.5) ** 2
        else:
            continue
        light = UsdLux.LightAPI(prim)
        radiance = (light.GetIntensityAttr().Get() or 1.0) * 2.0 ** (light.GetExposureAttr().Get() or 0.0)
        if light.GetNormalizeAttr().Get():
            radiance /= area
        light_object = bpy.data.objects[prim.GetName()]
        if light_object.data.type != "AREA":
            raise SystemExit(f"{prim.GetPath()} imported as a {light_object.data.type} light")
        light_object.data.energy = math.pi * radiance * area
        powered.append(str(prim.GetPath()))
    notes.append(
        "each RectLight and DiskLight has the power pi times its radiance times its area, its "
        f"radiance its intensity over its area where it normalizes: {len(powered)} lights"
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


def the_lights_as_rendered():
    """Every light as Blender renders it, after the import and what is put back."""
    lights = {}
    for light_object in sorted(bpy.data.objects, key=lambda candidate: candidate.name):
        if light_object.type != "LIGHT":
            continue
        light = light_object.data
        record = {
            "type": light.type,
            "energy": round(light.energy, 4),
            "color": [round(channel, 4) for channel in light.color],
        }
        if light.type in ("POINT", "SPOT"):
            record["radius"] = round(light.shadow_soft_size, 4)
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


def add_the_card(stage):
    """A plane where the presenter's card stands, as tall as the card and as wide as its video,
    shown only in the mask pass."""
    card = stage.GetPrimAtPath(CARD_PRIM)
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
    return {"prim": CARD_PRIM, "height": height, "width": width, "video_aspect": CARD_VIDEO_ASPECT}


def frame_the_shot(camera_object, default_pose, pose):
    pose = pose or default_pose
    camera_object.location = pose["translate"]
    camera_object.rotation_mode = "XYZ"
    camera_object.rotation_euler = [math.radians(value) for value in pose["rotateXYZ"]]


def clip_pose(frame):
    """The camera's pose at `frame` of `CLIP`."""
    t = frame / (CLIP["frames_per_second"] * CLIP["seconds"])
    eased = t * t * (3.0 - 2.0 * t)
    start, end = CLIP["start"], CLIP["end"]
    return {
        part: tuple(a + (b - a) * eased for a, b in zip(start[part], end[part]))
        for part in ("translate", "rotateXYZ")
    }


def clip_frames():
    """Every frame of `CLIP`, the last one at its end pose."""
    return range(CLIP["frames_per_second"] * CLIP["seconds"] + 1)


def camera_pose(stage):
    camera = stage.GetPrimAtPath(CAMERA_PRIM)
    return {
        "translate": tuple(camera.GetAttribute("xformOp:translate").Get()),
        "rotateXYZ": tuple(camera.GetAttribute("xformOp:rotateXYZ").Get()),
    }


def set_the_camera_lens(stage, camera_object):
    """The lens in millimetres: the import reads USD's apertures as tenths of a scene unit."""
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


def set_the_colour_management(scene):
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
    return {
        "display_device": "sRGB",
        "view_transform": VIEW_TRANSFORM,
        "look": "None",
        "exposure": 0.0,
        "gamma": 1.0,
        "dither": 0.0,
        "file": "PNG, RGB, 8 bit, sRGB",
    }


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


def render(scene, width, height, path):
    scene.render.resolution_x, scene.render.resolution_y = width, height
    scene.render.resolution_percentage = 100
    scene.render.filepath = str(path)
    started = time.monotonic()
    bpy.ops.render.render(write_still=True)
    return time.monotonic() - started


def main():
    parser = argparse.ArgumentParser(
        prog="render_virtual_set_reference.py",
        description="Render the virtual-set example's reference pictures.",
    )
    parser.add_argument("out", type=Path, help="the folder the pictures and reference.json go in")
    parser.add_argument(
        "--draft",
        action="store_true",
        help="only Cycles' default shot at 1280x720, at 128 samples: to light the set by",
    )
    parser.add_argument(
        "--clip",
        action="store_true",
        help="also render the moving clip in EEVEE, with a mask per frame",
    )
    options = parser.parse_args(sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else [])
    out = options.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    engines_to_render = {
        "cycles": (use_cycles, CYCLES_SAMPLES),
        "eevee": (use_eevee, EEVEE_SAMPLES),
    }
    shots, resolutions = SHOTS, RESOLUTIONS
    if options.draft:
        engines_to_render = {"cycles": (use_cycles, CYCLES_DRAFT_SAMPLES)}
        shots, resolutions = {"default": SHOTS["default"]}, RESOLUTIONS[:1]

    stage = Usd.Stage.Open(str(SET_USD))
    import_the_set()
    scene = bpy.context.scene
    notes = []
    dome = light_the_world_from_the_dome(stage, notes)
    shape_the_spots(stage, notes)
    power_the_area_lights(stage, notes)
    keep_the_glowing_surfaces_from_lighting(stage, notes)
    lights = the_lights_as_rendered()
    card = add_the_card(stage)
    camera_object = bpy.data.objects[Path(CAMERA_PRIM).name]
    scene.camera = camera_object
    lens = set_the_camera_lens(stage, camera_object)
    default_pose = camera_pose(stage)
    colour = set_the_colour_management(scene)
    scene.frame_set(1)

    engines = {}
    pictures = []
    for engine_name, (use_engine, samples) in engines_to_render.items():
        engines[engine_name] = use_engine(scene, samples)
        for shot_name, pose in shots.items():
            frame_the_shot(camera_object, default_pose, pose)
            for width, height in resolutions:
                name = f"{engine_name}-{shot_name}-{width}x{height}.png"
                seconds = render(scene, width, height, out / name)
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
        for frame in clip_frames():
            frame_the_shot(camera_object, default_pose, clip_pose(frame))
            name = f"eevee-clip-{frame:04d}-{clip_width}x{clip_height}.png"
            seconds = render(scene, clip_width, clip_height, out / name)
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

    mask = use_the_mask_pass(scene)
    if options.clip:
        for frame in clip_frames():
            frame_the_shot(camera_object, default_pose, clip_pose(frame))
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
    for shot_name, pose in shots.items():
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
        "scene": {
            "file": str(SET_USD.relative_to(REPOSITORY)),
            "sha256": sha256_of(SET_USD),
            "import": {"import_lights": True, "light_intensity_scale": 1.0, "scale": 1.0},
        },
        "script": {
            "file": str(Path(__file__).resolve().relative_to(REPOSITORY)),
            "sha256": sha256_of(__file__),
        },
        "camera": {"prim": CAMERA_PRIM, **lens},
        "shots": {
            name: {"pose": pose or default_pose, "overrides": shot_overrides(pose)}
            for name, pose in shots.items()
        },
        "clip": CLIP,
        "presenter_card": card,
        "restored_after_import": {"dome": dome, "notes": notes},
        "lights": lights,
        "colour_management": colour,
        "engines": {**engines, "mask": mask},
        "pictures": pictures,
    }
    (out / "reference.json").write_text(json.dumps(record, indent=2) + "\n")


main()
