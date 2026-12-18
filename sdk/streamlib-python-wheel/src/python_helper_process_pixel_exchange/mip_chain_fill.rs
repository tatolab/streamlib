// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;

use super::HelperProcessGpuExchangeClient;

impl HelperProcessGpuExchangeClient {
    /// Have the engine fill every level of a mip-chained surface below 0
    /// from its level 0, as a pass list of the fill alone.
    ///
    /// Returns once the engine's queue has the fill: the chain's next sampler
    /// is ordered after it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn fill_mip_chain(&self, python: Python<'_>, surface_id: &str) -> PyResult<()> {
        let fill = super::mip_chain_fill_pass_wire_entry(python, surface_id, None)?;
        self.run_one_pass(python, &fill)
    }
}
