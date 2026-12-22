// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a frame program's declaration hands back for its passes to name and
//! its frames to set: a value taken per frame, a selector, the rule of an
//! extent that follows the program's, and the GPU times of one tick.

use pyo3::prelude::*;

use super::super::gpu_surface_handle::PythonGpuSurfaceHandle;
use streamlib::sdk::iceoryx2::FrameProgramArenaValue;

/// What one value a program takes per frame is: the bytes of push
/// constants or of a uniform buffer, a draw's counts, a draw's viewport and
/// scissor, or a dispatch's group counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PerFrameValueKind {
    Bytes,
    DrawCounts,
    ViewportScissor,
    GroupCount,
}

impl PerFrameValueKind {
    /// How a refusal names this kind.
    pub(crate) fn named(self) -> &'static str {
        match self {
            Self::Bytes => "push-constant or uniform-buffer bytes",
            Self::DrawCounts => "draw counts",
            Self::ViewportScissor => "viewport and scissor",
            Self::GroupCount => "group counts",
        }
    }

    /// The frame method that sets a value of this kind.
    pub(crate) fn set_by(self) -> &'static str {
        match self {
            Self::Bytes => "set",
            Self::DrawCounts => "set_draw_counts",
            Self::ViewportScissor => "set_viewport_scissor",
            Self::GroupCount => "set_group_count",
        }
    }
}

/// Which declaration of which program a handle belongs to: each program
/// object is numbered in this process, and each of its declarations in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeclarationOfAProgram {
    pub(crate) program: u64,
    pub(crate) declaration: u64,
}

/// A value a frame program takes per frame, which each frame may set and
/// which holds what it was last set to otherwise: push-constant or
/// uniform-buffer bytes passed where a draw or a dispatch takes them, a
/// draw's counts, a draw's viewport and scissor, or a dispatch's group
/// counts. One value may be named by several passes; setting it sets each.
#[pyclass(name = "FrameProgramValue", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonFrameProgramValue {
    pub(crate) name: String,
    pub(crate) kind: PerFrameValueKind,
    pub(crate) declared_in: DeclarationOfAProgram,
    /// Its place among the values its declaration declares.
    pub(crate) index: usize,
    /// The bytes it holds until a frame sets it, for a value of bytes.
    pub(crate) initial: Vec<u8>,
}

#[pymethods]
impl PythonFrameProgramValue {
    /// What the declaration named it.
    #[getter]
    fn name(&self) -> &str {
        &self.name
    }
}

/// Bytes a draw takes as a uniform buffer, declared once, with a per-frame
/// value of bytes written into them at each of its offsets every frame:
/// passed as a draw's uniform-buffer binding.
#[pyclass(name = "FrameProgramPatchedBytes", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonFrameProgramPatchedBytes {
    pub(crate) declared_in: DeclarationOfAProgram,
    /// The declared bytes, the value's first bytes at each offset.
    pub(crate) bytes: Vec<u8>,
    pub(crate) value: Py<PythonFrameProgramValue>,
    pub(crate) patched_at_offsets: Vec<u32>,
}

#[pymethods]
impl PythonFrameProgramPatchedBytes {
    /// The per-frame value of bytes written into them at each of their
    /// offsets.
    #[getter]
    fn value(&self, python: Python<'_>) -> Py<PythonFrameProgramValue> {
        self.value.clone_ref(python)
    }
}

/// A binding or target of one pass that chooses, each frame, which of its
/// candidates it reads or writes: the first until a frame chooses another,
/// and whichever a frame chose last after.
#[pyclass(name = "FrameProgramSelector", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonFrameProgramSelector {
    pub(crate) name: String,
    pub(crate) declared_in: DeclarationOfAProgram,
    /// Its place among the selectors its declaration declares.
    pub(crate) index: usize,
    /// The surface id or stand-in each candidate is named by, in order.
    pub(crate) candidates: Vec<String>,
    /// The first candidate as it was passed, which the pass naming the
    /// selector is recorded with.
    pub(crate) first_candidate: Py<PyAny>,
    /// Each candidate passed as a surface handle, held while the program
    /// can choose it, and ordered after every tensor library's write each
    /// frame.
    pub(crate) candidate_handles: Vec<Py<PythonGpuSurfaceHandle>>,
}

#[pymethods]
impl PythonFrameProgramSelector {
    /// What the declaration named it.
    #[getter]
    fn name(&self) -> &str {
        &self.name
    }

    /// How many candidates it chooses among.
    #[getter]
    fn candidate_count(&self) -> usize {
        self.candidates.len()
    }
}

/// The extent of a texture or a draw's render area that follows the
/// program's: the extent each frame sets, each side shifted right by
/// `shift` and at least one pixel.
#[pyclass(name = "FrameProgramExtentRule", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonFrameProgramExtentRule {
    pub(crate) shift: u32,
}

#[pymethods]
impl PythonFrameProgramExtentRule {
    /// The bits each side of the program's extent is shifted right by.
    #[getter]
    fn shift(&self) -> u32 {
        self.shift
    }
}

/// The arena bytes of `value`, as a declaration holds a value's first bytes.
pub(crate) fn arena_bytes_of<Value: FrameProgramArenaValue>(value: Value) -> Vec<u8> {
    let mut bytes = vec![0u8; std::mem::size_of::<Value>()];
    value.write_into_the_arena(&mut bytes, 0);
    bytes
}

/// The extent `extent` comes to shifted right by `shift`, each side at
/// least one pixel, as the engine follows it.
pub(crate) fn extent_shifted(extent: (u32, u32), shift: u32) -> (u32, u32) {
    let shifted = |side: u32| side.checked_shr(shift).unwrap_or(0).max(1);
    (shifted(extent.0), shifted(extent.1))
}

/// How long the GPU spent on each pass of one tick of a frame program,
/// which arrive with a later tick's answer, named by the tick's number.
#[pyclass(
    name = "FrameProgramGpuTimes",
    module = "tatolab.sdk",
    frozen,
    skip_from_py_object
)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PythonFrameProgramGpuTimes {
    pub(crate) tick: u64,
    pub(crate) gpu_time_of_each_pass: Vec<(String, f64)>,
    pub(crate) passes_without_a_time: u32,
    pub(crate) gpu_execution_ms: Option<f64>,
}

#[pymethods]
impl PythonFrameProgramGpuTimes {
    /// The `tick` of the frame these times are of.
    #[getter]
    fn tick(&self) -> u64 {
        self.tick
    }

    /// How long the GPU spent on each pass the tick ran, each as its name
    /// and its milliseconds, in the program's order: from the pass before it
    /// finishing, or the tick starting, to this one finishing. The last
    /// passes are missing where the answer had no room for them, as many as
    /// `passes_without_a_time` counts.
    #[getter]
    fn gpu_time_of_each_pass(&self) -> Vec<(String, f64)> {
        self.gpu_time_of_each_pass.clone()
    }

    /// How many passes the tick ran whose GPU times the answer had no room
    /// for.
    #[getter]
    fn passes_without_a_time(&self) -> u32 {
        self.passes_without_a_time
    }

    /// How long the GPU spent on the tick's whole submission, from its first
    /// timestamp to its last, in milliseconds; `None` where the answer
    /// carried none.
    #[getter]
    fn gpu_execution_ms(&self) -> Option<f64> {
        self.gpu_execution_ms
    }
}
