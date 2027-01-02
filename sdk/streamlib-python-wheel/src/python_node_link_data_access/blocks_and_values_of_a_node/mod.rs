// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What `tatolab.sdk.performance` hands a helper of its node's: the blocks it times and the values
//! it reports. None of it raises, so measuring a node never fails it.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyString};
use streamlib::sdk::iceoryx2::{BlockUnderWay, HelperProcessLossCountBoardWriter, WhoseBlockItIs};

use super::PythonNodeLinkDataAccess;
use super::requests_to_the_engine::tell_each_request_to;
use crate::python_helper_project_clock::{
    HelperProcessProjectClock, this_helpers_project_is_recorded,
};

/// `name` as text; empty for one that is not a `str`, its unpaired surrogates replaced.
fn text_of<'name>(name: &'name Bound<'_, PyAny>) -> Cow<'name, str> {
    name.cast::<PyString>()
        .map_or(Cow::Borrowed(""), |name| name.to_string_lossy())
}

/// The functions of `asyncio` that say which task a thread runs.
struct AsyncioFunctions {
    /// Its `_get_running_loop`, as `current_task` alone raises where no loop runs.
    running_loop: Py<PyAny>,
    current_task: Py<PyAny>,
}

/// `asyncio`'s functions; `None` until something imported all of it.
fn asyncio_functions(python: Python<'_>) -> Option<&'static AsyncioFunctions> {
    static FUNCTIONS: PyOnceLock<AsyncioFunctions> = PyOnceLock::new();
    static IMPORTED_MODULES: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
    if let Some(functions) = FUNCTIONS.get(python) {
        return Some(functions);
    }
    let imported = IMPORTED_MODULES
        .get_or_try_init(python, || -> PyResult<_> {
            let modules = python.import("sys")?.getattr("modules")?;
            Ok(modules.cast_into::<PyDict>()?.unbind())
        })
        .ok()?;
    let asyncio = imported
        .bind(python)
        .get_item(intern!(python, "asyncio"))
        .ok()??;
    let functions = AsyncioFunctions {
        running_loop: asyncio.getattr("_get_running_loop").ok()?.unbind(),
        current_task: asyncio.getattr("current_task").ok()?.unbind(),
    };
    Some(FUNCTIONS.get_or_init(python, || functions))
}

/// The number of the async task this thread is running, if any.
pub(super) fn async_task_running(python: Python<'_>) -> Option<u64> {
    let functions = asyncio_functions(python)?;
    let running_loop = functions.running_loop.bind(python).call0().ok()?;
    if running_loop.is_none() {
        return None;
    }
    let task = functions
        .current_task
        .bind(python)
        .call1((running_loop,))
        .ok()?;
    (!task.is_none()).then(|| task.as_ptr() as u64)
}

/// The blocks one [`PythonTimedBlock`] has under way, in the order they began.
#[derive(Default)]
struct BlocksUnderWay {
    /// Kept apart from `others`, so the one block most have costs no allocation.
    only: Option<BlockUnderWay>,
    others: Vec<BlockUnderWay>,
}

impl BlocksUnderWay {
    fn add(&mut self, block: BlockUnderWay) {
        if self.only.is_none() && self.others.is_empty() {
            self.only = Some(block);
        } else {
            self.others.push(block);
        }
    }

    /// The only block under way; `None` where there are several or none.
    fn take_the_only_one(&mut self) -> Option<BlockUnderWay> {
        self.others.is_empty().then(|| self.only.take()).flatten()
    }

    /// The block begun last by `async_task`, or by this thread where it runs none, or where they
    /// began none, as for a generator begun on one thread and closed on another, by any other.
    fn take_the_one_begun_last_by(&mut self, async_task: Option<u64>) -> Option<BlockUnderWay> {
        if let Some(place) = self
            .others
            .iter()
            .rposition(|on| on.is_run_here(async_task))
        {
            return Some(self.others.remove(place));
        }
        if self
            .only
            .as_ref()
            .is_some_and(|on| on.is_run_here(async_task))
        {
            return self.only.take();
        }
        self.others.pop().or_else(|| self.only.take())
    }
}

/// Times a block of a helper's node's own code, as `tatolab.sdk.performance.timed_block` says.
#[pyclass(name = "TimedBlock", module = "tatolab.runtime", frozen)]
pub(crate) struct PythonTimedBlock {
    told_to: Py<PythonBlocksAndValuesOfThisHelpersNode>,
    name: Py<PyAny>,
    /// Several where threads or async tasks use one object at once, each finishing its own.
    under_way: Mutex<BlocksUnderWay>,
}

#[pymethods]
impl PythonTimedBlock {
    fn __enter__(&self, python: Python<'_>) {
        let Some(board) = self.told_to.get().board() else {
            return;
        };
        let block = board.begin_a_block_of_its_node(
            text_of(self.name.bind(python)),
            WhoseBlockItIs::TheNodesOwnCode,
            async_task_running(python),
            &HelperProcessProjectClock,
            this_helpers_project_is_recorded(),
        );
        self.under_way.lock().add(block);
    }

    fn __exit__(
        &self,
        python: Python<'_>,
        raised_type: &Bound<'_, PyAny>,
        _raised: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) {
        let Some(board) = self.told_to.get().board() else {
            return;
        };
        // Python runs other threads while it is asked which task this is, so not under the lock.
        let the_only_one = self.under_way.lock().take_the_only_one();
        let block = the_only_one.or_else(|| {
            let async_task = async_task_running(python);
            self.under_way.lock().take_the_one_begun_last_by(async_task)
        });
        if let Some(block) = block {
            let raised = !raised_type.is_none();
            board.finish_a_block_of_its_node(block, raised, &HelperProcessProjectClock);
        }
    }

    /// `function`, timed at each call.
    fn __call__<'py>(
        &self,
        python: Python<'py>,
        function: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        python
            .import("tatolab.sdk.performance")?
            .getattr("timed_at_each_call")?
            .call1((&self.name, function))
    }
}

/// A garbage collection under way, for `finish_a_garbage_collection`.
#[pyclass(name = "GarbageCollectionUnderWay", module = "tatolab.runtime", frozen)]
pub(crate) struct PythonGarbageCollectionUnderWay {
    /// `None` once it finished.
    under_way: Mutex<Option<BlockUnderWay>>,
}

/// Takes what a helper's node measures of itself to the helper's parent.
#[pyclass(
    name = "BlocksAndValuesOfThisHelpersNode",
    module = "tatolab.runtime",
    frozen
)]
pub(crate) struct PythonBlocksAndValuesOfThisHelpersNode {
    link_data_access: Py<PythonNodeLinkDataAccess>,
    tells_nobody: AtomicBool,
}

impl PythonBlocksAndValuesOfThisHelpersNode {
    /// `None` before the helper is set up, and in a process it forked.
    pub(super) fn board(&self) -> Option<&HelperProcessLossCountBoardWriter> {
        if self.tells_nobody.load(Ordering::Relaxed) {
            return None;
        }
        self.link_data_access
            .get()
            .loss_count_board_writer_of_this_helper()
    }
}

#[pymethods]
impl PythonBlocksAndValuesOfThisHelpersNode {
    #[new]
    fn new(link_data_access: Py<PythonNodeLinkDataAccess>) -> Self {
        Self {
            link_data_access,
            tells_nobody: AtomicBool::new(false),
        }
    }

    /// What times a block `name` of this helper's node.
    fn timed_block(this: Py<Self>, name: Py<PyAny>) -> PythonTimedBlock {
        PythonTimedBlock {
            told_to: this,
            name,
            under_way: Mutex::default(),
        }
    }

    /// Begin a garbage collection of `generation` on this thread, for
    /// `finish_a_garbage_collection`; `None` while the project is not recorded.
    fn begin_a_garbage_collection(
        &self,
        generation: u32,
    ) -> Option<PythonGarbageCollectionUnderWay> {
        let board = self
            .board()
            .filter(|_| this_helpers_project_is_recorded())?;
        let under_way = board.begin_a_block_of_its_node(
            Cow::Owned(format!("garbage collection of generation {generation}")),
            WhoseBlockItIs::ItsInterpreter,
            None,
            &HelperProcessProjectClock,
            true,
        );
        Some(PythonGarbageCollectionUnderWay {
            under_way: Mutex::new(Some(under_way)),
        })
    }

    /// Finish `collection`.
    fn finish_a_garbage_collection(&self, collection: &PythonGarbageCollectionUnderWay) {
        let under_way = collection.under_way.lock().take();
        if let Some((board, under_way)) = self.board().zip(under_way) {
            board.finish_a_block_of_its_node(under_way, false, &HelperProcessProjectClock);
        }
    }

    /// Be told of each request this helper makes to the engine from here on too.
    fn take_each_request_to_the_engine(this: Py<Self>) {
        tell_each_request_to(this);
    }

    /// Report that what `name` names is `value` now.
    #[pyo3(signature = (name, value))]
    fn report_a_value(&self, name: &Bound<'_, PyAny>, value: f64) {
        if let Some(board) = self.board() {
            board.write_a_value_of_its_node(
                &text_of(name),
                value,
                &HelperProcessProjectClock,
                this_helpers_project_is_recorded(),
            );
        }
    }

    /// Tell nothing more from here on, as in a process the node forked, blocks under way included.
    fn tell_nobody(&self) {
        self.tells_nobody.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
