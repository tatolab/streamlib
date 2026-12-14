// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a graphics batch's reply carries after the batch was answered at its
//! submit: the GPU times of the helper's earlier batches found complete since,
//! and the raise of a batch dropped past its project's budget of frames in
//! flight.

use pyo3::create_exception;
use pyo3::exceptions::PyBaseException;
use pyo3::prelude::*;

create_exception!(
    tatolab.runtime._engine,
    FrameDroppedAtTheFramesInFlightBudget,
    PyBaseException,
    "The node already has its project's budget of frames on the GPU, so the engine dropped this \
     frame: nothing of the batch was submitted. The rest of the call of the node's per-frame \
     function is skipped and the drop is counted, without the node being shown raising. A \
     `BaseException`, as `KeyboardInterrupt` is, so an `except Exception` in the frame does not \
     catch it."
);

/// How long the GPU spent on one batch of graphics draws this helper sent,
/// named by the number that batch's reply carried in `batch_number`.
#[pyclass(
    name = "GraphicsBatchGpuTimes",
    module = "tatolab.sdk",
    frozen,
    skip_from_py_object
)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PythonGraphicsBatchGpuTimes {
    pub(crate) batch_number: u64,
    pub(crate) gpu_time_of_each_draw_ms: Option<Vec<f64>>,
    pub(crate) gpu_execution_ms: Option<f64>,
}

#[pymethods]
impl PythonGraphicsBatchGpuTimes {
    /// The `batch_number` of the batch these times are of.
    #[getter]
    fn batch_number(&self) -> u64 {
        self.batch_number
    }

    /// How long the GPU spent on each draw of the batch, in milliseconds and
    /// the order they were recorded, from the draw before it finishing, or the
    /// batch starting, to this one finishing. `None` when the GPU's queue
    /// writes no timestamps.
    #[getter]
    fn gpu_time_of_each_draw_ms(&self) -> Option<Vec<f64>> {
        self.gpu_time_of_each_draw_ms.clone()
    }

    /// How long the GPU spent on the batch's whole submission, in
    /// milliseconds. `None` when the GPU's queue writes no timestamps.
    #[getter]
    fn gpu_execution_ms(&self) -> Option<f64> {
        self.gpu_execution_ms
    }
}

/// The GPU times a batch's reply carries for the helper's batches found
/// complete since its last reply; an entry the reply garbles is left out.
pub(crate) fn gpu_times_of_completed_batches_in(
    run_response: &Bound<'_, PyAny>,
) -> Vec<PythonGraphicsBatchGpuTimes> {
    let Ok(completed_batches) = run_response.get_item("gpu_times_of_completed_batches") else {
        return Vec::new();
    };
    let Ok(completed_batches) = completed_batches.try_iter() else {
        return Vec::new();
    };
    completed_batches
        .flatten()
        .filter_map(|completed_batch| {
            let field = |name: &str| completed_batch.get_item(name).ok();
            Some(PythonGraphicsBatchGpuTimes {
                batch_number: field("batch_number")?.extract().ok()?,
                gpu_time_of_each_draw_ms: field("gpu_time_of_each_draw_ms")
                    .and_then(|times| times.extract::<Vec<f64>>().ok()),
                gpu_execution_ms: field("gpu_execution_ms").and_then(|ms| ms.extract::<f64>().ok()),
            })
        })
        .collect()
}

/// The raise of a batch the reply says was dropped past the project's budget
/// of frames in flight, numbered `batch_number`.
pub(crate) fn raised_for_a_dropped_batch(batch_number: Option<u64>) -> PyErr {
    FrameDroppedAtTheFramesInFlightBudget::new_err(match batch_number {
        Some(batch_number) => format!(
            "batch {batch_number} of this node's graphics draws was dropped: the node already \
             has its project's budget of frames on the GPU"
        ),
        None => "a batch of this node's graphics draws was dropped: the node already has its \
                 project's budget of frames on the GPU"
            .to_string(),
    })
}
