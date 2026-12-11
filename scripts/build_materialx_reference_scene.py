# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Build the reference suite's MaterialX scene from Poly Haven's MaterialX downloads.

    python3 scripts/build_materialx_reference_scene.py OUT_DIR

It downloads each material of `MATERIALS` as Poly Haven publishes it in MaterialX, its document
and every image the document names, and writes `OUT_DIR/scene.usda`: three spheres on a floor
before a wall, each bound to its document through USD's `mtlx` render context, under a sphere
light that casts a soft shadow; the suite's wrapper adds the dome. Each material's universal
surface is a Preview Surface reading the same images for the same inputs of the document's
`standard_surface`, which is what Blender renders it with, its MaterialX import being partial.
`OUT_DIR/scene.json` records each download's
URL and SHA-256 and this script's SHA-256, and OUT_DIR is zipped beside it into the archive the
suite fetches, `materialx-<SHA-256>.zip`. Neither is ever committed.
"""

import argparse
import hashlib
import json
import math
import urllib.request
import xml.etree.ElementTree as ElementTree
import zipfile
from pathlib import Path

REPOSITORY = Path(__file__).resolve().parents[1]

#: Each material, by its Poly Haven asset, and the mesh it is bound to. All are CC0.
MATERIALS = {
    "herringbone_parquet": "Floor",
    "painted_plaster_wall": "Wall",
    "marble_01": "MarbleBall",
    "rusty_metal_02": "RustBall",
    "metal_plate": "PlateBall",
}

#: The size of the images downloaded.
IMAGE_SIZE = "1k"

#: Each ball's center, on the floor; the balls' radius.
BALLS = {"MarbleBall": (-0.8, 0.0), "RustBall": (0.0, -0.3), "PlateBall": (0.8, 0.0)}
BALL_RADIUS = 0.3

#: The `standard_surface` inputs a Preview Surface takes, the Preview Surface's input, its type,
#: the image's output it reads and, for an image, its color space.
PREVIEW_INPUTS = {
    "base_color": ("diffuseColor", "color3f", "rgb", "sRGB"),
    "specular_roughness": ("roughness", "float", "r", "raw"),
    "metalness": ("metallic", "float", "r", "raw"),
    "normal": ("normal", "normal3f", "rgb", "raw"),
}

USER_AGENT = {"User-Agent": "tatolab-reference-suite/1.0"}


def downloaded(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers=USER_AGENT), timeout=120) as response:
        return response.read()


def sha256_of(data):
    return hashlib.sha256(data).hexdigest()


def fetch_material(asset, materials, record):
    """Download `asset`'s MaterialX document and the images it names into `materials`, returning
    the document's path. Poly Haven's file listing may name another format of an image than its
    document does, so each image is fetched by the name the document gives it."""
    listing = json.loads(downloaded(f"https://api.polyhaven.com/files/{asset}"))
    url = listing["mtlx"][IMAGE_SIZE]["mtlx"]["url"]
    document = materials / Path(url).name
    data = downloaded(url)
    document.write_bytes(data)
    record.append({"file": str(document.relative_to(materials.parent)), "url": url, "sha256": sha256_of(data)})
    for image in ElementTree.parse(document).getroot().iter("input"):
        if image.get("type") != "filename":
            continue
        name = image.get("value")
        extension = name.rsplit(".", 1)[1]
        image_url = f"https://dl.polyhaven.org/file/ph-assets/Textures/{extension}/{IMAGE_SIZE}/{asset}/{Path(name).name}"
        target = materials / name
        target.parent.mkdir(parents=True, exist_ok=True)
        data = downloaded(image_url)
        target.write_bytes(data)
        record.append({"file": str(target.relative_to(materials.parent)), "url": image_url, "sha256": sha256_of(data)})
    return document


def preview_inputs_of(document):
    """Each Preview Surface input the document's `standard_surface` gives: an image file with its
    output and color space, or a value."""
    root = ElementTree.parse(document).getroot()
    images = {
        node.get("name"): next(i.get("value") for i in node.iter("input") if i.get("type") == "filename")
        for node in root.iter("image")
    }
    graph_outputs = {output.get("name"): output.get("nodename") for output in root.iter("output")}
    normal_maps = {node.get("name"): node.find("input[@name='in']").get("nodename") for node in root.iter("normalmap")}
    surface = next(root.iter("standard_surface"))
    inputs = {}
    for given in surface.iter("input"):
        if given.get("name") not in PREVIEW_INPUTS:
            continue
        name, type_name, output, color_space = PREVIEW_INPUTS[given.get("name")]
        node = graph_outputs.get(given.get("output"), given.get("nodename"))
        node = normal_maps.get(node, node)
        if node in images:
            inputs[name] = (type_name, ("image", images[node], output, color_space))
        elif given.get("value") is not None and given.get("name") != "normal":
            inputs[name] = (type_name, ("value", given.get("value")))
    return inputs


def usd_value(type_name, value):
    numbers = [float(part) for part in value.split(",")]
    return f"({', '.join(f'{n:g}' for n in numbers)})" if len(numbers) > 1 else f"{numbers[0]:g}"


def material_usda(asset, document, inputs):
    looks = f"/root/Looks/{asset}"
    shaders = [
        '            def Shader "st"\n            {\n                uniform token info:id = "UsdPrimvarReader_float2"\n'
        '                string inputs:varname = "st"\n                float2 outputs:result\n            }\n'
    ]
    connections = []
    for name, (type_name, (kind, *given)) in sorted(inputs.items()):
        if kind == "value":
            connections.append(f"                {type_name} inputs:{name} = {usd_value(type_name, given[0])}\n")
            continue
        file, output, color_space = given
        output_type = "float3" if output == "rgb" else "float"
        normal_scale = (
            "                float4 inputs:scale = (2, 2, 2, 1)\n                float4 inputs:bias = (-1, -1, -1, 0)\n"
            if name == "normal"
            else ""
        )
        shaders.append(
            f'            def Shader "{name}_image"\n            {{\n                uniform token info:id = "UsdUVTexture"\n'
            f"                asset inputs:file = @./materials/{file}@\n"
            f'                token inputs:sourceColorSpace = "{color_space}"\n'
            f'                token inputs:wrapS = "repeat"\n                token inputs:wrapT = "repeat"\n'
            f"                float2 inputs:st.connect = <{looks}/st.outputs:result>\n{normal_scale}"
            f"                {output_type} outputs:{output}\n            }}\n"
        )
        connections.append(f"                {type_name} inputs:{name}.connect = <{looks}/{name}_image.outputs:{output}>\n")
    return (
        f'        def Material "{asset}"\n        {{\n'
        f"            token outputs:surface.connect = <{looks}/Preview.outputs:surface>\n"
        f"            token outputs:mtlx:surface.connect = <{looks}/MaterialX.outputs:surface>\n"
        f'            def Shader "MaterialX"\n            {{\n                uniform token info:implementationSource = "sourceAsset"\n'
        f"                uniform asset info:mtlx:sourceAsset = @./materials/{document.name}@\n"
        f'                uniform token info:mtlx:sourceAsset:subIdentifier = "{asset}"\n'
        "                token outputs:surface\n            }\n"
        '            def Shader "Preview"\n            {\n                uniform token info:id = "UsdPreviewSurface"\n'
        f"{''.join(connections)}                token outputs:surface\n            }}\n"
        f"{''.join(shaders)}        }}\n"
    )


def mesh_usda(name, material, points, normals, st, counts, indices):
    def listed(values, form):
        return ", ".join(form(value) for value in values)

    def vector(v):
        return f"({v[0]:.6g}, {v[1]:.6g}, {v[2]:.6g})"

    return (
        f'        def Mesh "{name}" (\n            prepend apiSchemas = ["MaterialBindingAPI"]\n        )\n        {{\n'
        f'            uniform token subdivisionScheme = "none"\n'
        f"            int[] faceVertexCounts = [{listed(counts, str)}]\n"
        f"            int[] faceVertexIndices = [{listed(indices, str)}]\n"
        f"            point3f[] points = [{listed(points, vector)}]\n"
        f"            normal3f[] normals = [{listed(normals, vector)}] (\n"
        '                interpolation = "vertex"\n            )\n'
        f"            texCoord2f[] primvars:st = [{listed(st, lambda v: f'({v[0]:.6g}, {v[1]:.6g})')}] (\n"
        '                interpolation = "vertex"\n            )\n'
        f"            rel material:binding = </root/Looks/{material}>\n        }}\n"
    )


def ball(name, material, center, segments=96, rings=48):
    """A UV sphere resting on the floor at `center`, its seam duplicated so its st runs 0 to 2
    around it and 0 to 1 up it."""
    points, normals, st = [], [], []
    for ring in range(rings + 1):
        polar = math.pi * ring / rings
        for segment in range(segments + 1):
            azimuth = 2.0 * math.pi * segment / segments
            n = (math.sin(polar) * math.cos(azimuth), -math.cos(polar), -math.sin(polar) * math.sin(azimuth))
            normals.append(n)
            points.append((center[0] + BALL_RADIUS * n[0], BALL_RADIUS * (1.0 + n[1]), center[1] + BALL_RADIUS * n[2]))
            st.append((2.0 * segment / segments, ring / rings))
    indices = []
    for ring in range(rings):
        for segment in range(segments):
            first = ring * (segments + 1) + segment
            indices += [first, first + 1, first + segments + 2, first + segments + 1]
    return mesh_usda(name, material, points, normals, st, [4] * (rings * segments), indices)


def quad(name, material, corners, normal, st):
    return mesh_usda(name, material, corners, [normal] * 4, st, [4], [0, 1, 2, 3])


def scene_usda(materials):
    meshes = [
        quad("Floor", "herringbone_parquet", [(-4, 0, 4), (4, 0, 4), (4, 0, -1.5), (-4, 0, -1.5)], (0, 1, 0),
             [(0, 0), (4, 0), (4, 2.75), (0, 2.75)]),
        quad("Wall", "painted_plaster_wall", [(-4, 0, -1.5), (4, 0, -1.5), (4, 3.5, -1.5), (-4, 3.5, -1.5)], (0, 0, 1),
             [(0, 0), (4, 0), (4, 1.75), (0, 1.75)]),
    ]
    by_mesh = {mesh: asset for asset, mesh in MATERIALS.items()}
    meshes += [ball(name, by_mesh[name], center) for name, center in BALLS.items()]
    return (
        '#usda 1.0\n(\n    defaultPrim = "root"\n    metersPerUnit = 1\n    upAxis = "Y"\n)\n\n'
        'def Xform "root"\n{\n'
        '    def Scope "Geometry"\n    {\n' + "".join(meshes) + "    }\n\n"
        '    def Scope "Looks"\n    {\n' + "".join(materials) + "    }\n\n"
        '    def SphereLight "Key"\n    {\n        float inputs:intensity = 1200\n        float inputs:radius = 0.1\n'
        "        color3f inputs:color = (1, 0.95, 0.88)\n"
        "        double3 xformOp:translate = (1.6, 2.4, 1.8)\n"
        '        uniform token[] xformOpOrder = ["xformOp:translate"]\n    }\n'
        "}\n"
    )


def main():
    parser = argparse.ArgumentParser(description="Build the reference suite's MaterialX scene.")
    parser.add_argument("out", type=Path, help="the folder scene.usda and its materials go in")
    out = parser.parse_args().out.resolve()
    materials_folder = out / "materials"
    materials_folder.mkdir(parents=True, exist_ok=True)
    downloads, materials = [], []
    for asset in MATERIALS:
        document = fetch_material(asset, materials_folder, downloads)
        materials.append(material_usda(asset, document, preview_inputs_of(document)))
    scene = out / "scene.usda"
    scene.write_text(scene_usda(materials))
    record = {
        "script": {
            "file": str(Path(__file__).resolve().relative_to(REPOSITORY)),
            "sha256": sha256_of(Path(__file__).read_bytes()),
        },
        "source": "Poly Haven, CC0 1.0: https://polyhaven.com",
        "downloads": downloads,
        "scene": {"file": scene.name, "sha256": sha256_of(scene.read_bytes())},
    }
    (out / "scene.json").write_text(json.dumps(record, indent=2) + "\n")
    archive = zipped(out)
    print(f"{archive}: sha256 {sha256_of(archive.read_bytes())}")


def zipped(folder):
    """`folder`'s files zipped beside it as `materialx-<first 12 of its SHA-256>.zip`, in name order
    and dated alike, so the same files zip to the same bytes."""
    staged = folder.with_suffix(".zip")
    with zipfile.ZipFile(staged, "w", zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(p for p in folder.rglob("*") if p.is_file()):
            member = zipfile.ZipInfo(str(path.relative_to(folder)), date_time=(2026, 1, 1, 0, 0, 0))
            member.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(member, path.read_bytes())
    named = folder.parent / f"materialx-{sha256_of(staged.read_bytes())[:12]}.zip"
    staged.rename(named)
    return named


main()
