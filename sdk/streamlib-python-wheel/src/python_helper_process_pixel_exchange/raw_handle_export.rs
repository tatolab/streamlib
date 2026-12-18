// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::{HelperProcessGpuExchangeClient, escalate_round_trip_to_parent};

/// A surface whose memory this helper hands out as a raw handle, by its id,
/// as the engine orders the export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceHandedOutAsARawHandle<'surface> {
    /// A texture.
    Texture(&'surface str),
    /// A pixel buffer.
    PixelBuffer(&'surface str),
}

impl<'surface> SurfaceHandedOutAsARawHandle<'surface> {
    /// The id of the surface handed out.
    pub(crate) fn surface_id(self) -> &'surface str {
        match self {
            Self::Texture(surface_id) | Self::PixelBuffer(surface_id) => surface_id,
        }
    }
}

impl HelperProcessGpuExchangeClient {
    /// Have the engine order a raw-handle export of `surface` before the
    /// handle is handed out, since a raw handle carries no ordering of its
    /// own.
    ///
    /// - For a texture it returns once every write submitted to it has
    ///   completed, and every later batch writing it is answered only once
    ///   its write has.
    /// - For a pixel buffer it returns once every list of this helper copying
    ///   out of it has completed, and every later list of this helper copying
    ///   out of it is answered only once its copy has, until this helper lets
    ///   go of the pixel buffer. Lists of other helpers are not ordered.
    pub(crate) fn order_a_raw_handle_export(
        &self,
        python: Python<'_>,
        surface: SurfaceHandedOutAsARawHandle<'_>,
    ) -> PyResult<()> {
        let op = PyDict::new(python);
        op.set_item("op", "order_a_raw_handle_export")?;
        op.set_item("surface_id", surface.surface_id())?;
        if let SurfaceHandedOutAsARawHandle::PixelBuffer(_) = surface {
            op.set_item("of_a_pixel_buffer", true)?;
        }
        escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op).map(drop)
    }
}
