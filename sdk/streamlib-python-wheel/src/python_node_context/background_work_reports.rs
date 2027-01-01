// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The work a node reports doing in the background, on either view of its context and from any of
//! its threads: kept here, and handed to the thread that tells the parent, so no report waits
//! for one.

use std::sync::Arc;

use pyo3::prelude::*;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    BackgroundWorkOfOneNode, BackgroundWorkReportRefused,
};

/// The Python module and class that tell the parent of background work.
const MODULE_THAT_TELLS_THE_PARENT: &str = "tatolab.runtime._background_work_told_to_the_parent";
const CLASS_THAT_TELLS_THE_PARENT: &str = "BackgroundWorkToldToTheParent";

/// A node's background work and what tells its parent of it.
pub(super) struct BackgroundWorkReports {
    work: parking_lot::Mutex<(u64, BackgroundWorkOfOneNode)>,
    tells_the_parent: pyo3::sync::PyOnceLock<Py<PyAny>>,
    /// The bridge's blocking round trip; `None` in a process with no parent, where the work is
    /// kept and told to no one.
    escalate_request_to_parent: Option<Py<PyAny>>,
}

impl BackgroundWorkReports {
    pub(super) fn told_through(escalate_request_to_parent: Option<Py<PyAny>>) -> Arc<Self> {
        Arc::new(Self {
            work: parking_lot::Mutex::default(),
            tells_the_parent: pyo3::sync::PyOnceLock::new(),
            escalate_request_to_parent,
        })
    }

    /// Keep what `report` makes of the work and hand every piece on to be told, numbered so an
    /// older report handed on late never replaces a newer one.
    pub(super) fn report(
        &self,
        python: Python<'_>,
        report: impl FnOnce(&mut BackgroundWorkOfOneNode) -> Result<(), BackgroundWorkReportRefused>,
    ) -> PyResult<()> {
        let (reports_made, pieces_json) = {
            let mut kept = self.work.lock();
            let (reports_made, work) = &mut *kept;
            report(work)
                .map_err(|refusal| pyo3::exceptions::PyValueError::new_err(refusal.to_string()))?;
            *reports_made += 1;
            let pieces_json = serde_json::to_string(work.pieces())
                .map_err(|error| pyo3::exceptions::PyRuntimeError::new_err(error.to_string()))?;
            (*reports_made, pieces_json)
        };
        let Some(escalate_request_to_parent) = &self.escalate_request_to_parent else {
            return Ok(());
        };
        self.tells_the_parent
            .get_or_try_init(python, || {
                python
                    .import(MODULE_THAT_TELLS_THE_PARENT)?
                    .getattr(CLASS_THAT_TELLS_THE_PARENT)?
                    .call1((escalate_request_to_parent,))
                    .map(Bound::unbind)
            })?
            .bind(python)
            .call_method1("tell", (reports_made, pieces_json))?;
        Ok(())
    }
}
