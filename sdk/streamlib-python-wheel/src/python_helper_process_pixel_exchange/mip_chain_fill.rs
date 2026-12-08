// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::{HelperProcessGpuExchangeClient, escalate_round_trip_to_parent};

impl HelperProcessGpuExchangeClient {
    /// Have the engine fill every level of a mip-chained surface below 0
    /// from its level 0.
    ///
    /// Returns once the parent's fill has retired: the parent records,
    /// submits and waits before it answers, so the next sampler of the chain
    /// sees every level.
    pub(crate) fn fill_mip_chain(&self, python: Python<'_>, surface_id: &str) -> PyResult<()> {
        let op = PyDict::new(python);
        op.set_item("op", "fill_mip_chain")?;
        op.set_item("surface_id", surface_id)?;
        let settled_response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.note_the_texture_layouts_a_run_left(&settled_response);
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = settled_response;
        Ok(())
    }
}
