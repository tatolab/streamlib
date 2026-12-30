// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What `tatolab.sdk.performance` hands a helper of its node's: the blocks it times and the values
//! it reports. None of it raises, so measuring a node never fails it.

use std::borrow::Cow;

use parking_lot::Mutex;
use pyo3::prelude::*;
use pyo3::types::PyString;
use streamlib::sdk::iceoryx2::{BlockUnderWay, HelperProcessLossCountBoardWriter};

use super::PythonNodeLinkDataAccess;
use crate::python_helper_project_clock::{
    HelperProcessProjectClock, this_helpers_project_is_recorded,
};

/// A block a node began, for `finish_a_timed_block`.
#[pyclass(name = "TimedBlockUnderWay", module = "tatolab.runtime", frozen)]
pub(crate) struct PythonTimedBlockUnderWay {
    name: String,
    /// `None` once it finished.
    under_way: Mutex<Option<BlockUnderWay>>,
    /// Whether its name's average is among the node's timings in `graph`.
    also_a_timing: bool,
}

/// `name` as text; empty for one that is not a `str`, its unpaired surrogates replaced.
fn text_of<'name>(name: &'name Bound<'_, PyAny>) -> Cow<'name, str> {
    name.cast::<PyString>()
        .map_or(Cow::Borrowed(""), |name| name.to_string_lossy())
}

/// Takes what a helper's node measures of itself to the helper's parent.
#[pyclass(
    name = "BlocksAndValuesOfThisHelpersNode",
    module = "tatolab.runtime",
    frozen
)]
pub(crate) struct PythonBlocksAndValuesOfThisHelpersNode {
    link_data_access: Py<PythonNodeLinkDataAccess>,
}

impl PythonBlocksAndValuesOfThisHelpersNode {
    fn board(&self) -> Option<&HelperProcessLossCountBoardWriter> {
        self.link_data_access
            .get()
            .loss_count_board_writer_of_this_helper()
    }
}

#[pymethods]
impl PythonBlocksAndValuesOfThisHelpersNode {
    #[new]
    fn new(link_data_access: Py<PythonNodeLinkDataAccess>) -> Self {
        Self { link_data_access }
    }

    /// Begin the block `name` of this helper's node on this thread, or in the async task numbered
    /// `async_task`; `None` before the helper is set up. One that is not `also_a_timing` begins
    /// only while the project is recorded.
    #[pyo3(signature = (name, *, async_task, also_a_timing))]
    fn begin_a_timed_block(
        &self,
        name: &Bound<'_, PyAny>,
        async_task: Option<u64>,
        also_a_timing: bool,
    ) -> Option<PythonTimedBlockUnderWay> {
        let board = self.board()?;
        let is_recorded = this_helpers_project_is_recorded();
        if !is_recorded && !also_a_timing {
            return None;
        }
        let name = text_of(name).into_owned();
        let under_way = board.begin_a_block_of_its_node(
            &name,
            async_task,
            &HelperProcessProjectClock,
            is_recorded,
        );
        Some(PythonTimedBlockUnderWay {
            name,
            under_way: Mutex::new(Some(under_way)),
            also_a_timing,
        })
    }

    /// Finish `block`, `raised` saying whether it ended by raising.
    #[pyo3(signature = (block, *, raised))]
    fn finish_a_timed_block(&self, block: &PythonTimedBlockUnderWay, raised: bool) {
        let under_way = block.under_way.lock().take();
        if let Some((board, under_way)) = self.board().zip(under_way) {
            board.finish_a_block_of_its_node(&block.name, under_way, raised, block.also_a_timing);
        }
    }

    /// Report that what `name` names is `value` now, for the recording the project is under.
    #[pyo3(signature = (name, value))]
    fn report_a_value(&self, name: &Bound<'_, PyAny>, value: f64) {
        if let Some(board) = self.board().filter(|_| this_helpers_project_is_recorded()) {
            board.write_a_value_of_its_node(&text_of(name), value, &HelperProcessProjectClock);
        }
    }
}
