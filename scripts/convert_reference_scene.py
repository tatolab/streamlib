# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Convert a reference-suite scene that is not USD to USD in Blender, headless.

The reference suite grades Scene Render against Blender on the same file, so a glTF or FBX
scene is converted once by this script and the USD it writes is what both read. Run it with
Blender 5.2:

    blender -b --factory-startup --python scripts/convert_reference_scene.py -- SOURCE OUT_DIR \
        [--sun-strength WATTS_PER_SQUARE_METER]

It imports SOURCE (`.gltf`, `.glb` or `.fbx`) with the importer's defaults, re-saves every DDS
image as a PNG beside it, since Scene Render reads PNG, JPEG, Radiance HDR and OpenEXR but not
DDS, sets each sun to `--sun-strength` when it is given, and exports `OUT_DIR/scene.usda` with
its textures copied next to it. `OUT_DIR/conversion.json` records Blender's version, the
source's SHA-256, this script's SHA-256 and every setting.
"""

import argparse
import hashlib
import json
import shutil
import sys
import tempfile
from pathlib import Path

import bpy

REPOSITORY = Path(__file__).resolve().parents[1]

#: What `wm.usd_export` is asked for beyond its defaults: textures copied beside the file,
#: replacing any an earlier conversion left there, and named relative to it, the scene under one
#: root prim the suite's wrapper references.
USD_EXPORT_SETTINGS = {
    "export_textures_mode": "NEW",
    "overwrite_textures": True,
    "relative_paths": True,
    "root_prim_path": "/root",
    "export_materials": True,
    "generate_preview_surface": True,
    "export_lights": True,
    "export_cameras": False,
    "evaluation_mode": "RENDER",
}


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def import_the_source(source):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    suffix = source.suffix.lower()
    if suffix in (".gltf", ".glb"):
        bpy.ops.import_scene.gltf(filepath=str(source))
        return "import_scene.gltf, defaults"
    if suffix == ".fbx":
        bpy.ops.import_scene.fbx(filepath=str(source))
        return "import_scene.fbx, defaults"
    raise SystemExit(f"{source} is neither glTF nor FBX")


def resave_the_dds_images_as_png():
    """Save each DDS image as a PNG in a scratch folder and point the image at it, so the export
    copies the PNG beside the USD. Each PNG's name carries a hash of its DDS path, so two DDS
    files sharing a name in different folders stay two textures."""
    folder = Path(tempfile.mkdtemp(prefix="dds-as-png-"))
    resaved = []
    for image in bpy.data.images:
        if not image.filepath.lower().endswith(".dds"):
            continue
        dds = bpy.path.abspath(image.filepath)
        path_hash = hashlib.sha256(dds.encode()).hexdigest()[:8]
        png = folder / f"{Path(dds).stem}-{path_hash}.png"
        # An image the import has not read yet holds no pixels to save; reading it from its DDS
        # has to come before its path names the PNG.
        image.update()
        image.filepath_raw = str(png)
        image.file_format = "PNG"
        image.save()
        resaved.append(png.name)
    return folder, sorted(resaved)


def set_the_suns(strength):
    suns = [light for light in bpy.data.lights if light.type == "SUN"]
    before = sorted({round(sun.energy, 4) for sun in suns})
    for sun in suns:
        sun.energy = strength
    return {"suns": len(suns), "strength_imported": before, "strength_set": strength}


def main():
    parser = argparse.ArgumentParser(
        prog="convert_reference_scene.py",
        description="Convert a glTF or FBX reference-suite scene to USD.",
    )
    parser.add_argument("source", type=Path, help="the .gltf, .glb or .fbx to convert")
    parser.add_argument("out", type=Path, help="the folder scene.usda and its textures go in")
    parser.add_argument(
        "--sun-strength",
        type=float,
        help="the strength every sun is set to, where the source's own is not physical",
    )
    options = parser.parse_args(sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else [])
    source, out = options.source.resolve(), options.out.resolve()
    out.mkdir(parents=True, exist_ok=True)

    imported_with = import_the_source(source)
    scratch, resaved = resave_the_dds_images_as_png()
    suns = set_the_suns(options.sun_strength) if options.sun_strength is not None else None
    usd = out / "scene.usda"
    bpy.ops.wm.usd_export(filepath=str(usd), **USD_EXPORT_SETTINGS)
    shutil.rmtree(scratch)

    record = {
        "blender": {
            "version": bpy.app.version_string,
            "build_hash": bpy.app.build_hash.decode(),
            "build_date": bpy.app.build_date.decode(),
        },
        "source": {"file": source.name, "sha256": sha256_of(source)},
        "script": {
            "file": str(Path(__file__).resolve().relative_to(REPOSITORY)),
            "sha256": sha256_of(__file__),
        },
        "import": imported_with,
        "dds_resaved_as_png": resaved,
        "suns": suns,
        "usd_export": USD_EXPORT_SETTINGS,
        "scene": {"file": usd.name, "sha256": sha256_of(usd)},
    }
    (out / "conversion.json").write_text(json.dumps(record, indent=2) + "\n")


main()
