// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use streamlib::sdk::rhi::{PixelFormat, TextureFormat};

/// Parse a Python-facing format string, mapping the refusal into the
/// `ValueError` Python expects.
pub(crate) fn parse_pixel_format_name(name: &str) -> PyResult<PixelFormat> {
    PixelFormat::parse_wire_name(name).map_err(PyValueError::new_err)
}

/// The single-plane texture formats a texture can be acquired in.
fn texture_formats_a_texture_is_acquired_in() -> impl Iterator<Item = TextureFormat> {
    TextureFormat::EVERY_FORMAT
        .into_iter()
        .filter(|format| format.plane_count() == 1)
}

/// Texture formats travel to the parent as their wire spelling, which the host
/// parses. Validating the spelling here keeps the refusal on the caller's own
/// stack rather than arriving as an escalate failure.
pub(super) fn parse_texture_format_name(name: &str) -> PyResult<&'static str> {
    texture_formats_a_texture_is_acquired_in()
        .map(|format| format.wire_name())
        .find(|known| *known == name)
        .ok_or_else(|| {
            PyValueError::new_err(format!(
                "unknown texture format {name:?}; the formats a texture can be acquired in are \
                 {}",
                texture_formats_a_texture_is_acquired_in()
                    .map(|format| format.wire_name())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
}

#[cfg(test)]
mod pixel_format_name_round_trip_tests;
