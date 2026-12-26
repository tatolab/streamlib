# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The lights of the reference pictures: each one Blender's USD import made, powered, sized and shaped
as USD and Scene Render light by it, but the dome light, which is Blender's world."""

import math
import re

import bpy
from mathutils import Vector
from pxr import UsdGeom, UsdLux


# How far apart, in the units Blender places things in, a prim and the object made of it may stand.
SAME_PLACE_WITHIN = 1e-3


def where_the_import_stands(prim, y_is_up):
    """Where Blender's import places `prim`, whose Z is up whichever way the stage's is."""
    x, y, z = UsdGeom.XformCache().GetLocalToWorldTransform(prim).ExtractTranslation()
    return Vector((x, -z, y) if y_is_up else (x, y, z))


def imported_objects_of(stage, prims):
    """The object Blender's import made of each prim in `prims`, by the prim's name. The import
    renames all but one of the prims that share a name, so those are told apart by where they
    stand, leaving out one that no object, or more than one, stands with."""
    names = {}
    for prim in stage.Traverse():
        names[prim.GetName()] = names.get(prim.GetName(), 0) + 1
    y_is_up = UsdGeom.GetStageUpAxis(stage) == UsdGeom.Tokens.y
    bpy.context.view_layer.update()
    found, ambiguous, taken = [], [], set()
    for prim in prims:
        name = prim.GetName()
        if names[name] == 1:
            standing = [bpy.data.objects[name]] if name in bpy.data.objects else []
        else:
            place = where_the_import_stands(prim, y_is_up)
            standing = [
                candidate
                for candidate in bpy.data.objects
                if candidate.type == "LIGHT"
                and candidate.name not in taken
                and re.sub(r"\.\d{3,}$", "", candidate.name) == name
                and (candidate.matrix_world.translation - place).length <= SAME_PLACE_WITHIN
            ]
        if len(standing) == 1:
            taken.add(standing[0].name)
            found.append((prim, standing[0]))
        else:
            ambiguous.append(str(prim.GetPath()))
    return found, ambiguous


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
        + (f"; left as imported, not told apart from others of their names: {ambiguous}" if ambiguous else "")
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
        + (f"; left as imported, not told apart from others of their names: {ambiguous}" if ambiguous else "")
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
            + (f"; left as imported, not told apart from others of their names: {ambiguous}" if ambiguous else "")
        )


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
