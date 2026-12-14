// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;

use super::HelperProcessGpuExchangeClient;

impl HelperProcessGpuExchangeClient {
    /// Have the engine fill every level of a mip-chained surface below 0
    /// from its level 0, as a pass list of the fill alone.
    ///
    /// Returns once the parent's fill has retired: a list holding no draw is
    /// answered once its work is done, so the next sampler of the chain sees
    /// every level.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn fill_mip_chain(&self, python: Python<'_>, surface_id: &str) -> PyResult<()> {
        let fill = super::mip_chain_fill_pass_wire_entry(python, surface_id, None)?;
        self.run_one_pass(python, &fill)
    }
}
