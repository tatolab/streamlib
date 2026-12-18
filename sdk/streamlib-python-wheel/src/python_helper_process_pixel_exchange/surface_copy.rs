// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;

use super::HelperProcessGpuExchangeClient;

impl HelperProcessGpuExchangeClient {
    /// Have the engine copy one surface's pixels into another, as a pass list
    /// of the copy alone.
    ///
    /// Returns once the engine's queue has the copy, but into a pixel buffer,
    /// which returns once it has retired: the destination's next reader is
    /// ordered after the copy.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn copy_surface_to_surface(
        &self,
        python: Python<'_>,
        source_surface_id: &str,
        destination_surface_id: &str,
    ) -> PyResult<()> {
        let copy =
            super::copy_pass_wire_entry(python, source_surface_id, destination_surface_id, None)?;
        self.run_one_pass(python, &copy)
    }
}
