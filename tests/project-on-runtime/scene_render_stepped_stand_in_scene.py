# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The small scene the stepped-clock picture test draws in place of the virtual set: a mirror-like
metal floor for reflections, a pillar and a box that cast shadows from a sphere light and a sun,
and a camera whose transform's time samples move it across the set. While they are not played the
camera stands where they start. It has no dome light, whose light Scene Render builds on another
thread. Scene Render draws its plain Preview Surfaces through one MaterialX shader, which it does
build on another thread and takes up at a frame that depends on the machine, not the clock: until
then it draws them matte.
"""

import hashlib
import json
from pathlib import Path

#: The scene's asset UUID, fixed so the comp's graph can name it.
STAND_IN_SCENE_ASSET = "5f3c2a91-6d1e-4b7a-9c3f-0a8e2d4b6c17"
#: Where the scene and its asset sidecar sit in the project.
STAND_IN_SCENE_PATH = "stand-in-scene/stepped_stand_in.usda"

#: Each of a box's faces: its outward normal and its four corners, as signs of the half extents.
BOX_FACES = (
    ((0, 0, 1), ((-1, -1, 1), (1, -1, 1), (1, 1, 1), (-1, 1, 1))),
    ((0, 0, -1), ((1, -1, -1), (-1, -1, -1), (-1, 1, -1), (1, 1, -1))),
    ((1, 0, 0), ((1, -1, 1), (1, -1, -1), (1, 1, -1), (1, 1, 1))),
    ((-1, 0, 0), ((-1, -1, -1), (-1, -1, 1), (-1, 1, 1), (-1, 1, -1))),
    ((0, 1, 0), ((-1, 1, 1), (1, 1, 1), (1, 1, -1), (-1, 1, -1))),
    ((0, -1, 0), ((-1, -1, -1), (1, -1, -1), (1, -1, 1), (-1, -1, 1))),
)


def usd_tuple_literal(numbers: "tuple[float, ...]") -> str:
    """`numbers` as a USD tuple literal, such as `(0.0000, 1.0000, 0.0000)`."""
    return "(" + ", ".join(f"{number:.4f}" for number in numbers) + ")"


def box_mesh(name: str, center: "tuple[float, float, float]", half: "tuple[float, float, float]", look: str) -> str:
    """A box mesh `name` around `center`, `half` its half extents, bound to the material `look`."""
    points: "list[str]" = []
    normals: "list[str]" = []
    for normal, corners in BOX_FACES:
        for corner in corners:
            points.append(usd_tuple_literal(tuple(c + s * h for c, s, h in zip(center, corner, half))))
            normals.append(usd_tuple_literal(tuple(float(n) for n in normal)))
    return f'''    def Mesh "{name}" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {{
        int[] faceVertexCounts = [{", ".join(["4"] * 6)}]
        int[] faceVertexIndices = [{", ".join(str(index) for index in range(24))}]
        rel material:binding = </World/Looks/{look}>
        normal3f[] normals = [{", ".join(normals)}] (
            interpolation = "vertex"
        )
        point3f[] points = [{", ".join(points)}]
        uniform token subdivisionScheme = "none"
    }}
'''


def preview_surface(name: str, color: "tuple[float, float, float]", roughness: float, metallic: float) -> str:
    """A plain UsdPreviewSurface material `name`."""
    return f'''        def Material "{name}"
        {{
            token outputs:surface.connect = </World/Looks/{name}/Surface.outputs:surface>
            def Shader "Surface"
            {{
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = {usd_tuple_literal(color)}
                float inputs:roughness = {roughness}
                float inputs:metallic = {metallic}
                token outputs:surface
            }}
        }}
'''


def stand_in_scene_text() -> str:
    """The scene's `.usda` text."""
    return (
        '''#usda 1.0
(
    defaultPrim = "World"
    metersPerUnit = 1
    upAxis = "Y"
)

def Xform "World"
{
    def SphereLight "Key"
    {
        float inputs:radius = 0.1
        float inputs:intensity = 60
        color3f inputs:color = (1, 0.95, 0.9)
        double3 xformOp:translate = (-1.5, 3, 1.5)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
    def DistantLight "Sun"
    {
        float inputs:intensity = 2
        bool inputs:normalize = 1
        color3f inputs:color = (0.9, 0.95, 1)
        float3 xformOp:rotateXYZ = (-50, 30, 0)
        uniform token[] xformOpOrder = ["xformOp:rotateXYZ"]
    }
    def Camera "Shot"
    {
        float focalLength = 28
        float horizontalAperture = 36
        float verticalAperture = 20.25
        float2 clippingRange = (0.1, 50)
        double3 xformOp:translate = (-1.2, 1.4, 4)
        double3 xformOp:translate.timeSamples = {
            0: (-1.2, 1.4, 4),
            59: (1.2, 1.1, 3.4),
        }
        float3 xformOp:rotateXYZ = (-14, -16, 0)
        float3 xformOp:rotateXYZ.timeSamples = {
            0: (-14, -16, 0),
            59: (-12, 16, 0),
        }
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ"]
    }
'''
        + box_mesh("Floor", (0.0, -0.05, 0.0), (4.0, 0.05, 4.0), "Metal")
        + box_mesh("Pillar", (-0.9, 0.6, -0.6), (0.25, 0.6, 0.25), "Red")
        + box_mesh("Box", (0.0, 0.3, 0.0), (0.3, 0.3, 0.3), "Blue")
        + '''
    def Scope "Looks"
    {
'''
        + preview_surface("Metal", (0.8, 0.8, 0.82), 0.12, 1.0)
        + preview_surface("Red", (0.75, 0.12, 0.1), 0.5, 0.0)
        + preview_surface("Blue", (0.1, 0.25, 0.8), 0.35, 0.0)
        + """    }
}
"""
    )


def write_the_stand_in_scene(project_directory: Path) -> None:
    """Write the scene and its asset sidecar into `project_directory`, as files of its own."""
    scene = project_directory / STAND_IN_SCENE_PATH
    scene.parent.mkdir(parents=True, exist_ok=True)
    content = stand_in_scene_text().encode("utf-8")
    scene.write_bytes(content)
    (scene.parent / f"{scene.name}.asset.json").write_text(
        json.dumps(
            {
                "asset": STAND_IN_SCENE_ASSET,
                "content_byte_len": len(content),
                "content_sha256": hashlib.sha256(content).hexdigest(),
                "import_settings": {},
                "kind": "scene",
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
