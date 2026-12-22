# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
"""Write virtual-set-50-materials.comp.json: the 1080p stress project with 50 cubes added through
the Scene node's override layer, each bound to a Preview Surface of its own. The 50 hold values
of their own over 12 shaders, which differ in which inputs a texture feeds and through which
channel; the
textures are the set's own readers, connected to by path, so the override layer names no file."""
import itertools, json, sys, uuid
from pathlib import Path

stress = Path(sys.argv[1])
comp = json.loads((stress / "virtual-set-1080p.comp.json").read_text())
# The asset id stays the 1080p comp's: the staged project holds this comp alone, as `main`.
comp["display_name"] = "virtual-set-50-materials"

READERS = "/Set/Looks/Floor"
every_shape = list(itertools.product((None, "rgb"), (None, "rgb"), (None, "r", "g", "b"), (None, "r", "g", "b")))
# 12 shaders: the engine builds one kernel after another, about 1.3 s each on the rig, and a build
# not answered within 60 s turns every Preview Surface back to the color pass's shading for good.
SHADERS = [every_shape[(k * 5) % len(every_shape)] for k in range(12)]
shapes = [SHADERS[index % len(SHADERS)] for index in range(50)]

def cube(name, x, y, z, s, material):
    h = s / 2
    faces = [((0, 0, 1), [(-h, -h, h), (h, -h, h), (h, h, h), (-h, h, h)]),
             ((0, 0, -1), [(h, -h, -h), (-h, -h, -h), (-h, h, -h), (h, h, -h)]),
             ((1, 0, 0), [(h, -h, h), (h, -h, -h), (h, h, -h), (h, h, h)]),
             ((-1, 0, 0), [(-h, -h, -h), (-h, -h, h), (-h, h, h), (-h, h, -h)]),
             ((0, 1, 0), [(-h, h, h), (h, h, h), (h, h, -h), (-h, h, -h)]),
             ((0, -1, 0), [(-h, -h, -h), (h, -h, -h), (h, -h, h), (-h, -h, h)])]
    points = [p for _, quad in faces for p in quad]
    normals = [n for n, quad in faces for _ in quad]
    st = [(0, 0), (1, 0), (1, 1), (0, 1)] * 6
    fmt = lambda xs: ", ".join("(" + ", ".join(f"{v:g}" for v in t) + ")" for t in xs)
    return f'''    def Mesh "{name}" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {{
        int[] faceVertexCounts = [{", ".join(["4"] * 6)}]
        int[] faceVertexIndices = [{", ".join(str(i) for i in range(24))}]
        rel material:binding = </Set/Looks/Many{name[4:]}>
        normal3f[] normals = [{fmt(normals)}] (
            interpolation = "vertex"
        )
        point3f[] points = [{fmt(points)}]
        texCoord2f[] primvars:st = [{fmt(st)}] (
            interpolation = "vertex"
        )
        uniform token subdivisionScheme = "none"
        double3 xformOp:translate = ({x:g}, {y:g}, {z:g})
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }}
'''

meshes, materials = [], []
for index, (diffuse, normal, rough, metal) in enumerate(shapes):
    column, row = index % 10, index // 10
    meshes.append(cube(f"Cube{index:02d}", -1.6 + column * 0.36, 1.0 + row * 0.3, 1.2, 0.22, index))
    tint = ((index * 37) % 100 / 100, (index * 61) % 100 / 100, (index * 83) % 100 / 100)
    lines = [f'                uniform token info:id = "UsdPreviewSurface"']
    lines.append(f"                color3f inputs:diffuseColor.connect = <{READERS}/Diffuse.outputs:rgb>" if diffuse
                 else f"                color3f inputs:diffuseColor = ({tint[0]:g}, {tint[1]:g}, {tint[2]:g})")
    if normal:
        lines.append(f"                normal3f inputs:normal.connect = <{READERS}/Normal.outputs:rgb>")
    lines.append(f"                float inputs:roughness.connect = <{READERS}/Rough.outputs:{rough}>" if rough
                 else f"                float inputs:roughness = {0.2 + 0.6 * (index % 7) / 6:g}")
    lines.append(f"                float inputs:metallic.connect = <{READERS}/Rough.outputs:{metal}>" if metal
                 else f"                float inputs:metallic = {(index % 3) / 2:g}")
    lines.append("                token outputs:surface")
    body = "\n".join(lines)
    materials.append(f'''        def Material "Many{index:02d}"
        {{
            token outputs:surface.connect = </Set/Looks/Many{index:02d}/Surface.outputs:surface>
            def Shader "Surface"
            {{
{body}
            }}
        }}
''')

def orbit_samples() -> str:
    """The camera's translate and rotate time samples of an arc around the desk, 50 degrees to
    each side and back over 240 time codes."""
    import math
    translate, rotate = [], []
    for t in range(241):
        phase = t / 240
        angle = 50 * math.sin(2 * math.pi * phase)
        a = math.radians(angle)
        translate.append(f"{t}: ({4.4 * math.sin(a):.4f}, 1.95, {4.4 * math.cos(a):.4f})")
        rotate.append(f"{t}: (-9, {angle:.4f}, 0)")
    return (
        "    over \"Shot\"\n    {\n"
        f"        double3 xformOp:translate.timeSamples = {{ {', '.join(translate)} }}\n"
        f"        float3 xformOp:rotateXYZ.timeSamples = {{ {', '.join(rotate)} }}\n"
        "    }\n"
    )


def written(name: str, moving: bool, orbit: bool = False) -> int:
    """Write the comp `name`; `moving`, its camera sweeps sideways through 240 time samples,
    one a frame, which Scene Render plays."""
    camera = ""
    if orbit:
        camera = orbit_samples()
    elif moving:
        samples = ", ".join(f"{t}: ({-0.4 + 1.2 * (t if t <= 120 else 240 - t) / 120:.4f}, 1.95, 4.4)" for t in range(241))
        camera = f"    over \"Shot\"\n    {{\n        double3 xformOp:translate.timeSamples = {{ {samples} }}\n    }}\n"
    overrides = "#usda 1.0\n\nover \"Set\"\n{\n" + camera + "".join(meshes) + "    over \"Looks\"\n    {\n" + "".join(materials) + "    }\n}\n"
    variant = json.loads(json.dumps(comp))
    variant["display_name"] = name
    for node in variant["nodes"]:
        if node["type"] == "tatolab.scene:Scene":
            node["input_values"]["overrides"] = overrides
        if node["type"].endswith(":SceneRender") and (moving or orbit):
            node["input_values"]["play_camera_time_samples"] = True
    (stress / f"{name}.comp.json").write_text(json.dumps(variant, indent=1) + "\n")
    return len(overrides)

written("virtual-set-50-materials", False)
written("virtual-set-50-materials-orbit", False, orbit=True)
overrides = "x" * written("virtual-set-50-materials-moving", True)
print(len(shapes), "materials,", len(set(shapes)), "distinct shapes,", len(overrides), "bytes of overrides")
