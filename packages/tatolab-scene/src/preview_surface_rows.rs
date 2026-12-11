// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each Preview Surface a drawing translates to MaterialX, as the dictionaries the Python node
//! builds its MaterialX document and fills its shader's values from.

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use crate::drawing_textures::PreviewSurfaceCorners;
use crate::scene_drawing::{MaterialInput, OpacityMode, TextureChannel, TextureRead, TextureWrap};

/// `corners` as `{"index", "path", "inputs", "use_specular_workflow", "opacity_mode",
/// "opacity_threshold", "opaque", "see_through"}`: each input under its Preview Surface name as
/// its value's numbers or its texture read, `opacity_mode` `transparent` or `presence`, `opaque`
/// each opaque mesh's `(first corner, corner count)` and `see_through` each see-through mesh's
/// `(first corner, corner count, (x, y, z))`.
pub fn preview_surface_row<'py>(
    python: Python<'py>,
    corners: &PreviewSurfaceCorners,
) -> PyResult<Bound<'py, PyDict>> {
    let material = &corners.drawn;
    let specular = &material.specular;
    let inputs = PyDict::new(python);
    let colour = |input: &MaterialInput<[f32; 3]>| -> PyResult<Bound<'py, PyAny>> {
        match input {
            MaterialInput::Value(value) => Ok(value.into_pyobject(python)?.into_any()),
            MaterialInput::Texture(read) => Ok(texture_read(python, read)?.into_any()),
        }
    };
    let number = |input: &MaterialInput<f32>| -> PyResult<Bound<'py, PyAny>> {
        match input {
            MaterialInput::Value(value) => Ok([*value].into_pyobject(python)?.into_any()),
            MaterialInput::Texture(read) => Ok(texture_read(python, read)?.into_any()),
        }
    };
    let optional = |read: Option<&TextureRead>, value: &[f32]| -> PyResult<Bound<'py, PyAny>> {
        match read {
            Some(read) => Ok(texture_read(python, read)?.into_any()),
            None => Ok(value.into_pyobject(python)?.into_any()),
        }
    };
    inputs.set_item("diffuseColor", colour(&material.base_color)?)?;
    inputs.set_item("emissiveColor", colour(&material.emissive)?)?;
    inputs.set_item("specularColor", colour(&specular.specular_color)?)?;
    inputs.set_item("metallic", number(&material.metallic)?)?;
    inputs.set_item("roughness", number(&material.roughness)?)?;
    inputs.set_item("clearcoat", number(&specular.clearcoat)?)?;
    inputs.set_item("clearcoatRoughness", number(&specular.clearcoat_roughness)?)?;
    inputs.set_item("opacity", number(&material.opacity)?)?;
    inputs.set_item("ior", number(&specular.ior)?)?;
    inputs.set_item(
        "normal",
        optional(material.normal.as_ref(), &[0.0, 0.0, 1.0])?,
    )?;
    inputs.set_item("occlusion", optional(material.occlusion.as_ref(), &[1.0])?)?;
    let row = PyDict::new(python);
    row.set_item("index", corners.material)?;
    row.set_item("path", &material.path)?;
    row.set_item("inputs", inputs)?;
    row.set_item("use_specular_workflow", specular.use_specular_workflow)?;
    row.set_item(
        "opacity_mode",
        match material.opacity_mode {
            OpacityMode::Transparent => "transparent",
            OpacityMode::Presence => "presence",
        },
    )?;
    row.set_item("opacity_threshold", material.opacity_threshold)?;
    row.set_item(
        "opaque",
        PyList::new(
            python,
            corners
                .opaque
                .iter()
                .map(|range| (range.start, range.len())),
        )?,
    )?;
    row.set_item(
        "see_through",
        PyList::new(
            python,
            corners.see_through.iter().map(|mesh| {
                let [x, y, z] = mesh.middle;
                (mesh.first_corner, mesh.corner_count, (x, y, z))
            }),
        )?,
    )?;
    Ok(row)
}

/// One texture read as `{"image", "channel", "scale", "bias", "srgb", "wrap"}`: the index of its
/// image in the drawing's images, the channel it takes (`rgb`, `r`, `g`, `b` or `a`), its scale
/// and bias, whether it is made linear from sRGB first, and how it repeats across and down
/// (`repeat`, `clamp`, `mirror` or `black`).
fn texture_read<'py>(python: Python<'py>, read: &TextureRead) -> PyResult<Bound<'py, PyDict>> {
    let wrap = |wrap: TextureWrap| match wrap {
        TextureWrap::Repeat => "repeat",
        TextureWrap::Clamp => "clamp",
        TextureWrap::Mirror => "mirror",
        TextureWrap::Black => "black",
    };
    let texture = PyDict::new(python);
    texture.set_item("image", read.texture)?;
    texture.set_item(
        "channel",
        match read.channel {
            TextureChannel::Rgb => "rgb",
            TextureChannel::R => "r",
            TextureChannel::G => "g",
            TextureChannel::B => "b",
            TextureChannel::A => "a",
        },
    )?;
    texture.set_item("scale", read.scale)?;
    texture.set_item("bias", read.bias)?;
    texture.set_item("srgb", read.srgb)?;
    texture.set_item("wrap", (wrap(read.wrap[0]), wrap(read.wrap[1])))?;
    Ok(texture)
}
