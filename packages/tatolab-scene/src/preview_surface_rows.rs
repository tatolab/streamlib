// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each material a drawing draws through MaterialX, as the dictionaries the Python node builds its
//! shader and fills its shader's values from.

use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::drawing_textures::{
    CopiedCorners, MaterialXCorners, PreviewSurfaceCorners, SurfaceCorners,
};
use crate::python_values::named_numbers;
use crate::scene_drawing::{
    CLEARCOAT, CLEARCOAT_ROUGHNESS, DIFFUSE_COLOR, DrawnMaterial, EMISSIVE_COLOR, GltfPbrInputs,
    IOR, METALLIC, MaterialInput, NORMAL, OCCLUSION, OPACITY, OpacityMode, ROUGHNESS,
    SPECULAR_COLOR, TextureRead,
};

/// `corners` as `{"index", "path", "model", "inputs", "opacity", "opacity_mode", "glass",
/// "opaque", "see_through", "copied"}`: `model` the MaterialX node its surface is, and each input under the
/// name that node has for it as its value's numbers or its texture read. `opacity` is its number,
/// or `None` where a texture feeds it, `opacity_mode` `transparent` or `presence`, `glass` whether
/// what is behind it shows bent through it where the fragment lets light through, and its corners
/// as `set_corners` names them. The index is -1 for the meshes bound to no material.
pub fn preview_surface_row<'py>(
    python: Python<'py>,
    corners: &PreviewSurfaceCorners,
) -> PyResult<Bound<'py, PyDict>> {
    let material = &corners.drawn;
    let opacity = match &material.opacity {
        MaterialInput::Value(opacity) => Some(*opacity),
        MaterialInput::Texture(_) => None,
    };
    let row = PyDict::new(python);
    row.set_item("index", index_of(corners.material))?;
    row.set_item("path", &material.path)?;
    match material.gltf_pbr() {
        Some(gltf) => {
            row.set_item("model", "gltf_pbr")?;
            row.set_item("inputs", gltf_pbr_inputs(python, material, gltf)?)?;
            row.set_item("glass", gltf.transmitting.is_some())?;
        }
        None => {
            row.set_item("model", "UsdPreviewSurface")?;
            row.set_item("inputs", preview_surface_inputs(python, material)?)?;
            row.set_item("glass", opacity.is_some())?;
        }
    }
    row.set_item("opacity", opacity)?;
    row.set_item("opacity_mode", material.opacity_mode.as_str())?;
    set_corners(&row, &corners.corners)?;
    Ok(row)
}

/// `corners` as `{"index", "path", "document", "material", "images", "given", "opaque",
/// "see_through", "copied"}`: the MaterialX document the material draws through, the material of it
/// or `None` for its first, each image as the document names its file with its index in the
/// drawing's images, the values the stage gives the document's inputs, and its corners as
/// `set_corners` names them.
pub fn materialx_row<'py>(
    python: Python<'py>,
    corners: &MaterialXCorners,
) -> PyResult<Bound<'py, PyDict>> {
    let materialx = &corners.materialx;
    let row = PyDict::new(python);
    row.set_item("index", corners.material)?;
    row.set_item("path", &corners.path)?;
    row.set_item("document", &materialx.document)?;
    row.set_item("material", materialx.material.as_deref())?;
    let images: Vec<_> = materialx
        .images
        .iter()
        .map(|image| (image.file.as_str(), image.texture))
        .collect();
    row.set_item("images", images)?;
    row.set_item("given", named_numbers(materialx.given.clone()))?;
    set_corners(&row, &corners.corners)?;
    Ok(row)
}

/// The index a mesh's record names its material by: -1 for none.
fn index_of(material: Option<usize>) -> i64 {
    material.map_or(-1, |index| index as i64)
}

/// Set in `row` `opaque`, each opaque mesh's `(first corner, corner count)`, `see_through`, each
/// see-through mesh's `(first corner, corner count, (x, y, z))`, and `copied`, each mesh drawn as an
/// instanced object's copies' `(object, first corner, corner count, whether it is see-through)`.
fn set_corners(row: &Bound<'_, PyDict>, corners: &SurfaceCorners) -> PyResult<()> {
    let opaque = corners
        .opaque
        .iter()
        .map(|range| (range.start, range.len()));
    row.set_item("opaque", opaque.collect::<Vec<_>>())?;
    let see_through = corners.see_through.iter().map(|mesh| {
        let [x, y, z] = mesh.middle;
        (mesh.first_corner, mesh.corner_count, (x, y, z))
    });
    row.set_item("see_through", see_through.collect::<Vec<_>>())?;
    let copied = corners.copied.iter().map(|mesh| {
        let CopiedCorners {
            object,
            corners,
            see_through,
        } = mesh;
        (*object, corners.start, corners.len(), *see_through)
    });
    row.set_item("copied", copied.collect::<Vec<_>>())
}

/// The inputs of `material` as MaterialX's `UsdPreviewSurface` names them.
fn preview_surface_inputs<'py>(
    python: Python<'py>,
    material: &DrawnMaterial,
) -> PyResult<Bound<'py, PyDict>> {
    let specular = &material.specular;
    let inputs = PyDict::new(python);
    inputs.set_item(DIFFUSE_COLOR.name, color(python, &material.base_color)?)?;
    inputs.set_item(EMISSIVE_COLOR.name, color(python, &material.emissive)?)?;
    inputs.set_item(
        SPECULAR_COLOR.name,
        color(python, &specular.specular_color)?,
    )?;
    inputs.set_item(METALLIC.name, number(python, &material.metallic)?)?;
    inputs.set_item(ROUGHNESS.name, number(python, &material.roughness)?)?;
    inputs.set_item(CLEARCOAT.name, number(python, &specular.clearcoat)?)?;
    inputs.set_item(
        CLEARCOAT_ROUGHNESS.name,
        number(python, &specular.clearcoat_roughness)?,
    )?;
    inputs.set_item(OPACITY.name, number(python, &material.opacity)?)?;
    inputs.set_item(IOR.name, number(python, &specular.ior)?)?;
    inputs.set_item(
        NORMAL.name,
        optional(python, material.normal.as_ref(), &NORMAL.default)?,
    )?;
    inputs.set_item(
        OCCLUSION.name,
        optional(python, material.occlusion.as_ref(), &[OCCLUSION.default])?,
    )?;
    if let Some(heights) = &material.displacement {
        inputs.set_item("displacement", texture_read(python, heights)?)?;
    }
    inputs.set_item(
        "useSpecularWorkflow",
        [i32::from(specular.use_specular_workflow)],
    )?;
    inputs.set_item(
        "opacityMode",
        [match material.opacity_mode {
            OpacityMode::Transparent => 0,
            OpacityMode::Presence => 1,
        }],
    )?;
    inputs.set_item("opacityThreshold", [material.opacity_threshold])?;
    Ok(inputs)
}

/// The inputs of `material`, a glTF file's holding `gltf` past its Preview Surface, as
/// MaterialX's `gltf_pbr` names them. A normal no texture feeds is left out: the surface's own.
fn gltf_pbr_inputs<'py>(
    python: Python<'py>,
    material: &DrawnMaterial,
    gltf: &GltfPbrInputs,
) -> PyResult<Bound<'py, PyDict>> {
    let specular = &material.specular;
    let (whole, no_volume) = (MaterialInput::Value(1.0), MaterialInput::Value(0.0));
    let (opacity, alpha, alpha_cutoff, thickness) = match &gltf.transmitting {
        Some(transmission) => (
            &material.opacity,
            &transmission.alpha,
            transmission.alpha_cutoff,
            &transmission.thickness,
        ),
        None => (
            &whole,
            &material.opacity,
            material.opacity_threshold,
            &no_volume,
        ),
    };
    let inputs = PyDict::new(python);
    inputs.set_item("base_color", color(python, &material.base_color)?)?;
    inputs.set_item("metallic", number(python, &material.metallic)?)?;
    inputs.set_item("roughness", number(python, &material.roughness)?)?;
    inputs.set_item(
        "occlusion",
        optional(python, material.occlusion.as_ref(), &[OCCLUSION.default])?,
    )?;
    inputs.set_item("transmission", number(python, &what_is_left_of(opacity))?)?;
    inputs.set_item("specular", number(python, &gltf.specular)?)?;
    inputs.set_item("specular_color", color(python, &gltf.specular_color)?)?;
    inputs.set_item("sheen_color", color(python, &gltf.sheen_color)?)?;
    inputs.set_item("sheen_roughness", number(python, &gltf.sheen_roughness)?)?;
    inputs.set_item("ior", number(python, &specular.ior)?)?;
    inputs.set_item("alpha", number(python, alpha)?)?;
    // MaterialX numbers cutting a surface away by its alpha 1, and blending it by it 2.
    inputs.set_item("alpha_mode", [if alpha_cutoff > 0.0 { 1 } else { 2 }])?;
    inputs.set_item("alpha_cutoff", [alpha_cutoff])?;
    inputs.set_item("clearcoat", number(python, &specular.clearcoat)?)?;
    inputs.set_item(
        "clearcoat_roughness",
        number(python, &specular.clearcoat_roughness)?,
    )?;
    inputs.set_item("emissive", color(python, &material.emissive)?)?;
    inputs.set_item("thickness", number(python, thickness)?)?;
    for (name, normal) in [
        ("normal", &material.normal),
        ("clearcoat_normal", &gltf.clearcoat_normal),
    ] {
        if let Some(read) = normal {
            inputs.set_item(name, texture_read(python, read)?)?;
        }
    }
    Ok(inputs)
}

/// One less `share`.
fn what_is_left_of(share: &MaterialInput<f32>) -> MaterialInput<f32> {
    match share {
        MaterialInput::Value(share) => MaterialInput::Value(1.0 - share),
        MaterialInput::Texture(read) => MaterialInput::Texture(TextureRead {
            scale: read.scale.map(|scale| -scale),
            bias: read.bias.map(|bias| 1.0 - bias),
            ..read.clone()
        }),
    }
}

fn color<'py>(python: Python<'py>, input: &MaterialInput<[f32; 3]>) -> PyResult<Bound<'py, PyAny>> {
    input_object(python, input, |value| value.to_vec())
}

fn number<'py>(python: Python<'py>, input: &MaterialInput<f32>) -> PyResult<Bound<'py, PyAny>> {
    input_object(python, input, |value| vec![*value])
}

/// `read` where there is one, or the numbers of `value`.
fn optional<'py>(
    python: Python<'py>,
    read: Option<&TextureRead>,
    value: &[f32],
) -> PyResult<Bound<'py, PyAny>> {
    match read {
        Some(read) => Ok(texture_read(python, read)?.into_any()),
        None => Ok(value.into_pyobject(python)?.into_any()),
    }
}

/// `input` as its value's numbers, as `numbers` lists them, or its texture read.
fn input_object<'py, T>(
    python: Python<'py>,
    input: &MaterialInput<T>,
    numbers: impl Fn(&T) -> Vec<f32>,
) -> PyResult<Bound<'py, PyAny>> {
    match input {
        MaterialInput::Value(value) => Ok(numbers(value).into_pyobject(python)?.into_any()),
        MaterialInput::Texture(read) => Ok(texture_read(python, read)?.into_any()),
    }
}

/// One texture read as `{"image", "channel", "scale", "bias", "srgb", "wrap", "second_set",
/// "placement"}`: the index of its
/// image in the drawing's images, the channel it takes (`rgb`, `r`, `g`, `b` or `a`), its scale
/// and bias, whether it is made linear from sRGB first, and how it repeats across and down
/// (`repeat`, `clamp`, `mirror` or `black`), whether it is read at the second of its material's sets
/// of texture coordinates, and how those are placed on it, as `TexturePlacement`'s `across`, `up`
/// and `moved`, or `None` for as they are.
fn texture_read<'py>(python: Python<'py>, read: &TextureRead) -> PyResult<Bound<'py, PyDict>> {
    let texture = PyDict::new(python);
    texture.set_item("image", read.texture)?;
    texture.set_item("channel", read.channel.as_str())?;
    texture.set_item("scale", read.scale)?;
    texture.set_item("bias", read.bias)?;
    texture.set_item("srgb", read.srgb)?;
    texture.set_item("wrap", (read.wrap[0].as_str(), read.wrap[1].as_str()))?;
    texture.set_item("second_set", read.coordinates.of_the_second_set)?;
    let placement = read.coordinates.placement;
    texture.set_item(
        "placement",
        placement.map(|placed| (placed.across, placed.up, placed.moved)),
    )?;
    Ok(texture)
}
