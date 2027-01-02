// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long this helper's node waits for the engine to answer each request it makes, told to its
//! parent among its blocks while the project is recorded. A request is made from Python, from
//! native code or as a frame program's tick, each over a channel of its own.

use std::borrow::Cow;
use std::sync::OnceLock;

use parking_lot::Mutex;
use pyo3::prelude::*;
use streamlib::sdk::iceoryx2::{
    BlockUnderWay, HelperProcessLossCountBoardWriter, RequestToTheEngine, WhoseBlockItIs,
};

use super::blocks_and_values_of_a_node::{
    PythonBlocksAndValuesOfThisHelpersNode, async_task_running,
};
use crate::python_helper_project_clock::{
    HelperProcessProjectClock, this_helpers_project_is_recorded,
};

/// What this helper's requests are told to, once its node is loaded.
static REQUESTS_ARE_TOLD_TO: OnceLock<Py<PythonBlocksAndValuesOfThisHelpersNode>> = OnceLock::new();

/// Tell `told_to` of each request this helper makes from here on.
pub(super) fn tell_each_request_to(told_to: Py<PythonBlocksAndValuesOfThisHelpersNode>) {
    let _ = REQUESTS_ARE_TOLD_TO.set(told_to);
}

/// The number of the async task this thread is running, if any, for [`WaitForTheEngine::to_do`];
/// `None` while the project is not recorded.
pub(crate) fn async_task_running_while_recorded(python: Python<'_>) -> Option<u64> {
    this_helpers_project_is_recorded()
        .then(|| async_task_running(python))
        .flatten()
}

/// A wait for the engine that began.
pub(crate) struct WaitForTheEngine {
    told_on: &'static HelperProcessLossCountBoardWriter,
    under_way: BlockUnderWay,
}

impl WaitForTheEngine {
    /// Begin to wait for the engine to do `op` on this thread, in `async_task` where it runs one;
    /// `None` while the project is not recorded.
    ///
    /// Touches no Python, so a thread that may not be attached can ask, as native code's do.
    pub(crate) fn to_do(op: &str, async_task: Option<u64>) -> Option<Self> {
        if !this_helpers_project_is_recorded() {
            return None;
        }
        let told_on = REQUESTS_ARE_TOLD_TO.get()?.get().board()?;
        Some(Self {
            told_on,
            under_way: told_on.begin_a_block_of_its_node(
                Cow::Owned(format!("request {op}")),
                WhoseBlockItIs::ARequestToTheEngine,
                async_task,
                &HelperProcessProjectClock,
                true,
            ),
        })
    }

    /// Finish it, `request` having been answered, or refused or never answered where `raised`;
    /// `None` for one never sent.
    pub(crate) fn finish(self, request: Option<RequestToTheEngine>, raised: bool) {
        let under_way = match request {
            Some(request) => self.under_way.having_waited_on(request),
            None => self.under_way,
        };
        self.told_on
            .finish_a_block_of_its_node(under_way, raised, &HelperProcessProjectClock);
    }
}

/// A wait for the engine under way, for `finish_waiting_for_the_engine`.
#[pyclass(name = "WaitForTheEngine", module = "tatolab.runtime", frozen)]
pub(crate) struct PythonWaitForTheEngine {
    /// `None` once it finished.
    under_way: Mutex<Option<WaitForTheEngine>>,
}

/// Begin to wait on this thread for the engine to do `op`, for `finish_waiting_for_the_engine`;
/// `None` while the project is not recorded.
#[pyfunction]
pub(crate) fn begin_to_wait_for_the_engine(
    python: Python<'_>,
    op: &str,
) -> Option<PythonWaitForTheEngine> {
    let async_task = async_task_running_while_recorded(python);
    WaitForTheEngine::to_do(op, async_task).map(|wait| PythonWaitForTheEngine {
        under_way: Mutex::new(Some(wait)),
    })
}

/// Finish `wait`, the request known by `request_id`, which took `byte_count` to send, having been
/// answered, or refused or never answered where `raised`.
#[pyfunction]
pub(crate) fn finish_waiting_for_the_engine(
    wait: &PythonWaitForTheEngine,
    request_id: &str,
    byte_count: usize,
    raised: bool,
) {
    let under_way = wait.under_way.lock().take();
    if let Some(under_way) = under_way {
        let request = RequestToTheEngine::known_by(request_id, byte_count);
        under_way.finish(Some(request), raised);
    }
}
