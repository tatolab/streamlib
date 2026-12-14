// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::{HelperProcessGpuExchangeClient, escalate_round_trip_to_parent};

impl HelperProcessGpuExchangeClient {
    /// Have the engine order a raw-handle export of the texture `surface_id`
    /// after its writes, before the handle is handed out: returns once every
    /// write submitted to it has completed, and every later batch writing it
    /// is answered only once its write has.
    pub(crate) fn order_a_raw_handle_export(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<()> {
        let op = PyDict::new(python);
        op.set_item("op", "order_a_raw_handle_export")?;
        op.set_item("surface_id", surface_id)?;
        escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op).map(drop)
    }
}
