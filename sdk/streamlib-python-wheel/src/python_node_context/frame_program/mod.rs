// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained frame program: declared once, through the builders a pass
//! list records with, as one `declare_frame_program` naming it, and run each
//! frame from a delta handed to the engine through shared memory, laid out
//! as the declaration's reply lays it out, with nothing sent over the
//! helper's socket.

#[cfg(test)]
mod another_rate_tests;
mod answered;
mod declaration;
mod declaration_pass_recording;
#[cfg(test)]
mod declaration_patched_binding_tests;
#[cfg(test)]
mod declaration_reentrancy_tests;
#[cfg(test)]
mod declaration_refusal_tests;
mod declaration_resources;
mod declaration_sent;
#[cfg(test)]
mod declaration_shared_values_tests;
#[cfg(test)]
mod declaration_tests;
#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
mod exported_tests;
mod frame;
#[cfg(test)]
mod frame_scope_tests;
#[cfg(test)]
mod frame_split_and_refused_resource_tests;
#[cfg(test)]
mod frame_tests;
mod frames_named_for_one_import;
mod handles;
#[cfg(test)]
mod imports_read_tests;
mod layout;
#[cfg(test)]
mod meshes_built_again_tests;
mod pixel_buffers_read;
#[cfg(test)]
mod pixel_buffers_read_tests;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use parking_lot::Mutex;
use pyo3::exceptions::{PyAttributeError, PyImportError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody;
use streamlib::sdk::iceoryx2::FrameProgramPassEnableBits;

use super::gpu_surface_handle::PythonGpuSurfaceHandle;
use super::pass_list::{PythonPassList, RecordedPass};
use super::pass_list_textures::TextureTheEngineHoldsForAList;
use crate::helper_process_frame_program_channel::HelperProcessFrameProgramChannel;
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;

use pixel_buffers_read::TickReadingPixelBuffers;

pub(crate) use declaration::PythonFrameProgramDeclaration;
pub(crate) use frame::PythonFrameProgramFrame;
pub(crate) use handles::{
    PythonFrameProgramExtentRule, PythonFrameProgramGpuTimes, PythonFrameProgramPatchedBytes,
    PythonFrameProgramSelector, PythonFrameProgramValue,
};

use frames_named_for_one_import::FramesNamedForOneImport;
use handles::DeclarationOfAProgram;
use layout::RetainedDeclarationReplied;

/// `tatolab.sdk.FrameProgramRefused`, which a refused declaration or frame
/// raises, so a package catches it by type.
fn frame_program_refused_class(python: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    python
        .import("tatolab.sdk._frame_program_refused")?
        .getattr("FrameProgramRefused")
}

/// The refusal of `program` for `reason` as an exception of `refused_class`. A
/// project's SDK may be older than that class: the refusal is then a
/// `RuntimeError` with the same message, `reason` and `refused_resource`.
fn a_refusal_raised_as(
    python: Python<'_>,
    refused_class: PyResult<Bound<'_, PyAny>>,
    program: &str,
    reason: &str,
    refused_resource: Option<&str>,
) -> PyErr {
    static WARNED_OF_AN_OLDER_SDK: AtomicBool = AtomicBool::new(false);

    let not_made = match refused_class {
        Ok(class) => {
            return class
                .call1((program, reason, refused_resource))
                .map_or_else(|not_made| not_made, PyErr::from_value);
        }
        Err(not_made) => not_made,
    };
    if !not_made.is_instance_of::<PyImportError>(python)
        && !not_made.is_instance_of::<PyAttributeError>(python)
    {
        return not_made;
    }
    if !WARNED_OF_AN_OLDER_SDK.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            program,
            %not_made,
            "a frame program's refusal is raised as a RuntimeError, as each after it: this \
             project's SDK has no FrameProgramRefused"
        );
    }
    let refusal = PyRuntimeError::new_err(format!("frame program {program:?}: {reason}"));
    let raised = refusal.value(python);
    if let Err(attribute_refused) = raised
        .setattr("reason", reason)
        .and_then(|()| raised.setattr("refused_resource", refused_resource))
    {
        tracing::warn!(
            program,
            %attribute_refused,
            "a frame program's refusal is raised without its reason or resource"
        );
    }
    refusal
}

/// The number the next frame program made in this process is told apart by.
static NEXT_FRAME_PROGRAM_NUMBER: AtomicU64 = AtomicU64::new(1);

/// The most ticks whose pass names are kept for the GPU times a later
/// answer carries.
const TICKS_WHOSE_PASS_NAMES_ARE_KEPT: usize = 256;

/// What one frame holds of a program's values: the arena, the enable bits
/// and the extent, each as the last frame that ran left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrameProgramValuesHeld {
    pub(crate) arena: Vec<u8>,
    pub(crate) enabled: FrameProgramPassEnableBits,
    pub(crate) extent: [u32; 2],
}

/// One place of a per-frame value in a delta's arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlaceInTheArena {
    pub(crate) offset: u32,
    pub(crate) size: u32,
}

/// A selector as a declaration's frames choose through it: its name, the
/// surface id or stand-in of each candidate, and the byte its choice is at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SelectorOfTheDeclaration {
    pub(crate) name: String,
    pub(crate) candidates: Vec<String>,
    pub(crate) offset: u32,
}

/// The names a declaration gives its passes, in the program's order.
pub(crate) type PassNames = Arc<[Arc<str>]>;

/// The declaration a program's frames run: what its reply laid out, the
/// channel its deltas travel, and what it holds from one frame to the next.
pub(crate) struct FrameProgramDeclared {
    pub(crate) replied: RetainedDeclarationReplied,
    pub(crate) declared_in: DeclarationOfAProgram,
    pub(crate) channel: Arc<HelperProcessFrameProgramChannel>,
    /// The places of each value, by its place among the declaration's.
    pub(crate) value_places: Vec<Vec<PlaceInTheArena>>,
    pub(crate) selectors: Vec<SelectorOfTheDeclaration>,
    pub(crate) enable_flags: Vec<String>,
    /// The stand-in of the import each imported slot of a delta reads.
    pub(crate) import_slots: Arc<[String]>,
    /// The frames named for each imported slot, by its place among them. A
    /// tick shares them, so what it read is known though the program was
    /// declared again while it ran.
    pub(crate) frames_named_for_each_import: Arc<Mutex<Vec<FramesNamedForOneImport>>>,
    pub(crate) follows_an_extent: bool,
    pub(crate) pass_names: PassNames,
    /// What each resource of the declaration was named by, by its place.
    pub(crate) resources_named_by: Arc<[String]>,
    /// Each texture following the program's extent, by its stand-in, with
    /// the bits its extent shifts the program's right by.
    pub(crate) textures_following_the_extent: Vec<(String, u32)>,
    pub(crate) held: FrameProgramValuesHeld,
    /// The textures the engine holds for the program, its exports among
    /// them.
    pub(crate) held_by_the_engine: Vec<TextureTheEngineHoldsForAList>,
    /// The passes as recorded, holding every surface, kernel and buffer they
    /// name for as long as the declaration runs.
    #[expect(dead_code, reason = "held for its references, never read")]
    pub(super) recorded_passes: Vec<RecordedPass>,
    /// Every surface handle the passes bind and every selector candidate
    /// that is one, which each frame orders after every tensor library's
    /// write to it.
    pub(crate) handles_each_frame_orders: Arc<[Py<PythonGpuSurfaceHandle>]>,
}

/// The frame one export of a program published in its latest frame: the
/// export, by its place among the resources, and the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FrameOneExportPublished {
    pub(crate) export: u32,
    pub(crate) frame: GpuPoolSlotFrameDescriptorBody,
}

/// The handle made of the frame the latest frame exported through one ring.
pub(crate) struct HandleOfAnExportedFrame {
    pub(crate) output_pool_key: String,
    pub(crate) handle: Py<PythonGpuSurfaceHandle>,
}

/// The frames the latest frame of the declaration a program runs exported,
/// the tick that frame was and the extent it ran at, and the handles made
/// of them; nothing before a frame of the declaration ran.
#[derive(Default)]
pub(crate) struct FramesTheLatestFrameExported {
    pub(crate) tick: u64,
    pub(crate) extent: [u32; 2],
    pub(crate) frames: Vec<FrameOneExportPublished>,
    pub(crate) handles: Vec<HandleOfAnExportedFrame>,
}

/// The pass names of the declaration one tick ran.
pub(crate) struct PassNamesOfATick {
    pub(crate) tick: u64,
    pub(crate) pass_names: PassNames,
}

/// Where one program stands.
#[derive(Default)]
pub(crate) struct FrameProgramState {
    declarations: u64,
    pub(crate) declared: Option<FrameProgramDeclared>,
    pub(crate) ticks: u64,
    pub(crate) pass_names_of_recent_ticks: VecDeque<PassNamesOfATick>,
    /// The ticks whose answer named pixel buffers the GPU reads after it,
    /// until a later answer carries the GPU time of it or of another of them
    /// whose batch is numbered after its own. In the order their answers were
    /// noted, and the first noted are let go of past those kept.
    ticks_reading_pixel_buffers: Vec<TickReadingPixelBuffers>,
    pub(crate) latest_exported: FramesTheLatestFrameExported,
    /// An arena buffer no frame holds, which the next frame copies the held
    /// arena into rather than allocating one.
    pub(crate) spare_arena: Vec<u8>,
    /// The GPU times answers carried that no frame that ran has handed to
    /// the node: an answer that drops or refuses its frame keeps those it
    /// carries for the next frame that runs.
    pub(crate) gpu_times_kept_for_the_next_frame_that_runs: Vec<PythonFrameProgramGpuTimes>,
    /// Whether a frame of the program is open: entered, and not left.
    pub(crate) a_frame_is_open: bool,
}

/// What a test runs once, at the place a hook of the program names, set
/// before and taken as it runs.
#[cfg(test)]
#[derive(Default)]
pub(super) struct TestHookRunOnce(Mutex<Option<Box<dyn FnOnce() + Send>>>);

#[cfg(test)]
impl TestHookRunOnce {
    /// Run `run` the next time the hook's place is reached.
    pub(super) fn set(&self, run: Box<dyn FnOnce() + Send>) {
        *self.0.lock() = Some(run);
    }

    /// Run what was set, once, with the hook's lock let go.
    pub(super) fn run_taken(&self) {
        let run = self.0.lock().take();
        if let Some(run) = run {
            run();
        }
    }
}

/// A frame's GPU work declared once and run each frame from a delta: its
/// passes, their resources and every value they read are resolved by the
/// engine as the program is declared, so a frame sends only the values it
/// sets, in shared memory, and the helper's socket carries nothing.
///
/// `with program.declare() as declaration:` declares it, through every
/// builder a pass list has; `with program.frame() as frame:` runs one frame.
/// Declaring it again sends a new declaration, which the next frame runs.
/// A node holds one program object per name.
#[pyclass(name = "FrameProgram", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonFrameProgram {
    pub(crate) name: String,
    identity: u64,
    pub(crate) helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    pub(crate) state: Mutex<FrameProgramState>,
    /// What a test runs while the next export it asks for is named, with
    /// the program's state let go.
    #[cfg(test)]
    pub(super) while_the_next_export_is_named: TestHookRunOnce,
    /// What a test runs while the next declaration's channel is acquired,
    /// before the declaration is kept, with the GIL let go.
    #[cfg(test)]
    pub(super) while_the_next_declaration_is_kept: TestHookRunOnce,
}

impl PythonFrameProgram {
    /// The program this node keeps under `name`: the one made the first time
    /// the name was asked for, through `helper_process_exchange_client`, the
    /// node's one client, which keeps it.
    pub(crate) fn of_this_node(
        python: Python<'_>,
        name: &str,
        helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    ) -> PyResult<Py<Self>> {
        let Some(exchange_client) = helper_process_exchange_client else {
            return Py::new(python, Self::named(name, None)?);
        };
        let mut kept = exchange_client.frame_programs_of_this_node().lock();
        if let Some(program) = kept.get(name) {
            return Ok(program.clone_ref(python));
        }
        let program = Py::new(
            python,
            Self::named(name, Some(Arc::clone(&exchange_client)))?,
        )?;
        kept.insert(name.to_string(), program.clone_ref(python));
        Ok(program)
    }

    /// A program named `name`, declared and run through
    /// `helper_process_exchange_client`.
    pub(crate) fn named(
        name: &str,
        helper_process_exchange_client: Option<Arc<HelperProcessGpuExchangeClient>>,
    ) -> PyResult<Self> {
        if name.is_empty() {
            return Err(PyValueError::new_err(
                "a frame program is kept under its name; give it one",
            ));
        }
        Ok(Self {
            name: name.to_string(),
            identity: NEXT_FRAME_PROGRAM_NUMBER.fetch_add(1, Ordering::Relaxed),
            helper_process_exchange_client,
            state: Mutex::default(),
            #[cfg(test)]
            while_the_next_export_is_named: TestHookRunOnce::default(),
            #[cfg(test)]
            while_the_next_declaration_is_kept: TestHookRunOnce::default(),
        })
    }

    /// The client this program is declared and run through, refused where
    /// this helper has none.
    pub(crate) fn exchange_client(&self) -> PyResult<&Arc<HelperProcessGpuExchangeClient>> {
        self.helper_process_exchange_client
            .as_ref()
            .ok_or_else(super::gpu_unreachable_from_a_helper_process_error)
    }

    /// The refusal of this program for `why`.
    pub(crate) fn refused(&self, why: impl std::fmt::Display) -> PyErr {
        Python::attach(|python| self.refused_naming_a_resource(python, why, None))
    }

    /// The refusal of this program for `why`, naming `resource`, the name its
    /// declaration gave the texture the engine refused, where one was: the
    /// SDK's `FrameProgramRefused`, or a `RuntimeError` saying the same where
    /// the project's SDK has no such class.
    pub(crate) fn refused_naming_a_resource(
        &self,
        python: Python<'_>,
        why: impl std::fmt::Display,
        resource: Option<&str>,
    ) -> PyErr {
        a_refusal_raised_as(
            python,
            frame_program_refused_class(python),
            &self.name,
            &why.to_string(),
            resource,
        )
    }
}

#[pymethods]
impl PythonFrameProgram {
    /// The name the engine keeps the program under.
    #[getter]
    fn name(&self) -> &str {
        &self.name
    }

    /// The epoch of the declaration the program's frames run; `None` before
    /// one was kept.
    #[getter]
    fn epoch(&self) -> Option<u32> {
        self.state
            .lock()
            .declared
            .as_ref()
            .map(|declared| declared.replied.epoch)
    }

    /// Open the scope the program is declared in; `extent` is the extent a
    /// texture or a render area following the program's extent comes to
    /// until a frame sets another, required where one follows it.
    #[pyo3(signature = (extent = None))]
    fn declare(
        slf: &Bound<'_, Self>,
        extent: Option<(u32, u32)>,
    ) -> PyResult<PythonFrameProgramDeclaration> {
        let program = slf.get();
        let declaration = {
            let mut state = program.state.lock();
            state.declarations += 1;
            state.declarations
        };
        Ok(PythonFrameProgramDeclaration {
            program: slf.clone().unbind(),
            list: Py::new(
                slf.py(),
                PythonPassList::recording_a_frame_program_declaration(
                    program.helper_process_exchange_client.clone(),
                ),
            )?,
            declared_in: DeclarationOfAProgram {
                program: program.identity,
                declaration,
            },
            extent,
            recording: Mutex::default(),
        })
    }

    /// Open the scope one frame of the program runs in, from the values the
    /// frame before left: leaving it sends the frame's delta and waits for
    /// the engine's answer. Refused before the program is declared.
    fn frame(slf: &Bound<'_, Self>) -> PyResult<PythonFrameProgramFrame> {
        if slf.get().state.lock().declared.is_none() {
            return Err(PyRuntimeError::new_err(format!(
                "frame program {:?} is not declared; declare it with `with \
                 program.declare() as declaration:` before its first frame",
                slf.get().name
            )));
        }
        Ok(PythonFrameProgramFrame::of(slf.clone().unbind()))
    }

    /// The frame the program's latest frame published for the texture it
    /// exports through `ring`, to write to an output pin; raises before a
    /// frame of the declaration the program runs has run, and for a ring it
    /// exports nothing through.
    fn exported(
        &self,
        python: Python<'_>,
        ring: &Bound<'_, PyAny>,
    ) -> PyResult<Py<PythonGpuSurfaceHandle>> {
        let output_pool_key: String = ring.getattr("output_pool_key")?.extract()?;
        self.frame_the_latest_frame_exported(python, &output_pool_key)
    }
}
