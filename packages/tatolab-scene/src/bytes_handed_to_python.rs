// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a drawing holds, as the bytes a texture or a buffer is filled from.

use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::scene_drawing::TextureTexels;

/// Little-endian bytes of `floats`, as vertices and a float texture's texels are uploaded.
pub fn float_bytes<'py>(python: Python<'py>, floats: &[f32]) -> PyResult<Bound<'py, PyBytes>> {
    PyBytes::new_with(python, size_of_val(floats), |bytes| {
        for (written, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
            *written = value.to_le_bytes();
        }
        Ok(())
    })
}

/// `texels` as the bytes they are uploaded as, a float's little-endian.
pub fn texels_as_bytes<'py>(python: Python<'py>, texels: &TextureTexels) -> Bound<'py, PyBytes> {
    match texels {
        TextureTexels::Rgba8(rgba) => PyBytes::new(python, rgba),
        TextureTexels::Rgba16Float(halves) => PyBytes::new(
            python,
            &halves
                .iter()
                .flat_map(|half| half.to_le_bytes())
                .collect::<Vec<u8>>(),
        ),
    }
}
