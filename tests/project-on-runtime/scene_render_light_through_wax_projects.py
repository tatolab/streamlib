# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Two thin slabs lit from behind alone, as Scene Render draws them from the front: light soaks into
the one on the left, and into the one on the right, of the same color, none does."""

import hashlib
import json
from pathlib import Path

from scene_render_light_through_wax_probes import ReportsTheColorOfEachHalf
from scene_render_stepped_stand_in_scene import box_mesh
from tatolab.scene import Scene, SceneRender
from tatolab.sdk import Asset, CompBuilder, graph_generator

#: The scene's asset UUID, fixed so the comp's graph can name it.
SLABS_ASSET = "0d6f5f0e-52f5-4a53-9a5e-6a6f4f0c2b8d"
#: Where the scene and its asset sidecar sit in the project.
SLABS_PATH = "slabs/slabs.usda"

LOOK_DOCUMENT = """<?xml version="1.0"?>
<materialx version="1.39">
  <open_pbr_surface name="surface" type="surfaceshader">
    <input name="base_color" type="color3" value="0.8, 0.6, 0.5" />
    <input name="specular_weight" type="float" value="0" />
    <input name="subsurface_weight" type="float" value="SHARE_THAT_SOAKS" />
    <input name="subsurface_color" type="color3" value="0.8, 0.6, 0.5" />
    <input name="subsurface_radius" type="float" value="0.02" />
    <input name="subsurface_radius_scale" type="color3" value="1, 0.4, 0.2" />
  </open_pbr_surface>
  <surfacematerial name="look" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="surface" />
  </surfacematerial>
</materialx>
"""


def look(name: str) -> str:
    """A material drawn by the document `name`.mtlx beside the scene."""
    return f'''        def Material "{name}"
        {{
            token outputs:mtlx:surface.connect = </World/Looks/{name}/Surface.outputs:surface>
            def Shader "Surface"
            {{
                uniform token info:implementationSource = "sourceAsset"
                uniform asset info:mtlx:sourceAsset = @./{name}.mtlx@
                uniform token info:mtlx:sourceAsset:subIdentifier = "look"
                token outputs:surface
            }}
        }}
'''


def slabs_text() -> str:
    """The scene's `.usda` text."""
    half = (0.3, 0.3, 0.004)
    return (
        """#usda 1.0
(
    defaultPrim = "World"
    metersPerUnit = 1
    upAxis = "Y"
)

def Xform "World"
{
    def SphereLight "Behind"
    {
        float inputs:radius = 0.1
        float inputs:intensity = 60
        double3 xformOp:translate = (0, 0, -0.8)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
    def Camera "Shot"
    {
        float focalLength = 36
        float horizontalAperture = 36
        float verticalAperture = 20.25
        float2 clippingRange = (0.1, 50)
        double3 xformOp:translate = (0, 0, 1.4)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
"""
        + box_mesh("Left", (-0.35, 0.0, 0.0), half, "Wax")
        + box_mesh("Right", (0.35, 0.0, 0.0), half, "Painted")
        + """
    def Scope "Looks"
    {
"""
        + look("Wax")
        + look("Painted")
        + """    }
}
"""
    )


def write_the_slabs(project_directory: Path) -> None:
    """Write the scene, its documents and its asset sidecar into `project_directory`."""
    scene = project_directory / SLABS_PATH
    scene.parent.mkdir(parents=True, exist_ok=True)
    for name, share in (("Wax", "1"), ("Painted", "0")):
        (scene.parent / f"{name}.mtlx").write_text(LOOK_DOCUMENT.replace("SHARE_THAT_SOAKS", share), encoding="utf-8")
    content = slabs_text().encode("utf-8")
    scene.write_bytes(content)
    sidecar = {
        "asset": SLABS_ASSET,
        "content_byte_len": len(content),
        "content_sha256": hashlib.sha256(content).hexdigest(),
        "import_settings": {},
        "kind": "scene",
    }
    (scene.parent / f"{scene.name}.asset.json").write_text(json.dumps(sidecar, indent=2) + "\n", encoding="utf-8")


@graph_generator
def two_slabs_lit_from_behind(comp_builder: CompBuilder) -> None:
    """The slabs into Scene Render, without the light that bounces around them, into the node that
    reports their colors."""
    scene = comp_builder.add(Scene, name="scene", input_values={"scene": Asset(SLABS_ASSET)})
    scene_render = comp_builder.add(
        SceneRender,
        name="scene_render",
        input_values={"width": 320, "height": 180, "ambient_occlusion": False, "reflections": False, "bounced_light": False},
    )
    reporter = comp_builder.add(ReportsTheColorOfEachHalf, name="reporter")
    comp_builder.connect(scene.output("stage"), scene_render.input("scene"))
    comp_builder.connect(scene_render.output("render"), reporter.input("picture"))
