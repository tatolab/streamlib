// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a frame program's declaration names beside its passes: its
//! selectors, the fallback of each temporal history's previous view, its
//! imported slots, and the textures the engine holds for it, of a fixed
//! extent or following the program's.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use super::super::gpu_surface_handle::PythonGpuSurfaceHandle;
use super::super::kernels::bound_surface_id;
use super::super::pass_list_textures::{PythonPassListTexture, TemporalHistoryView};
use super::declaration::{HistoryFallback, PythonFrameProgramDeclaration, WhenNeverWritten};
use super::handles::PythonFrameProgramSelector;

#[pymethods]
impl PythonFrameProgramDeclaration {
    /// A selector choosing each frame among `candidates`, each a surface
    /// handle, a texture this declaration names, or a surface id: passed
    /// once, as one binding, binding element, color target or depth target
    /// of one draw or dispatch, which reads or writes the first until a
    /// frame chooses another.
    fn selector(
        &self,
        python: Python<'_>,
        name: &str,
        candidates: Vec<Bound<'_, PyAny>>,
    ) -> PyResult<Py<PythonFrameProgramSelector>> {
        self.refuse_once_closed()?;
        let Some(first_candidate) = candidates.first() else {
            return Err(PyValueError::new_err(format!(
                "selector {name:?} chooses among no candidate; it names at least one"
            )));
        };
        let named = candidates
            .iter()
            .map(|candidate| bound_surface_id(name, candidate))
            .collect::<PyResult<Vec<_>>>()?;
        let mut recording = self.recording.lock();
        if recording
            .selectors
            .iter()
            .any(|known| known.get().name == name)
        {
            return Err(PyValueError::new_err(format!(
                "this declaration already names a selector {name:?}; each is named once"
            )));
        }
        let selector = Py::new(
            python,
            PythonFrameProgramSelector {
                name: name.to_string(),
                declared_in: self.declared_in,
                index: recording.selectors.len(),
                candidates: named,
                first_candidate: first_candidate.clone().unbind(),
                candidate_handles: candidates
                    .iter()
                    .filter_map(|candidate| {
                        candidate
                            .cast::<PythonGpuSurfaceHandle>()
                            .ok()
                            .map(|handle| handle.clone().unbind())
                    })
                    .collect(),
            },
        )?;
        recording.selectors.push(selector.clone_ref(python));
        recording.selector_uses.push(None);
        Ok(selector)
    }

    /// What the previous view `previous` of a temporal history reads in a
    /// frame no frame before wrote it: cleared to `clear`, or, through the
    /// selector `selector` that names it, that selector's candidate `reads`.
    #[pyo3(signature = (previous, clear = None, selector = None, reads = None))]
    fn when_never_written(
        &self,
        previous: &Bound<'_, PythonPassListTexture>,
        clear: Option<Vec<f32>>,
        selector: Option<&Bound<'_, PythonFrameProgramSelector>>,
        reads: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        self.refuse_once_closed()?;
        let previous = previous.get();
        if previous.history_view != Some(TemporalHistoryView::Previous) {
            return Err(PyValueError::new_err(
                "only the previous view of a temporal history reads something when never \
                 written; pass the first texture `temporal_history` answers",
            ));
        }
        let fallback = match (clear, selector, reads) {
            (Some(clear), None, None) => WhenNeverWritten::Clear(clear),
            (None, Some(selector), Some(reads)) => {
                let selector = selector.get();
                if selector.declared_in != self.declared_in {
                    return Err(PyValueError::new_err(format!(
                        "selector {:?} was declared in another declaration",
                        selector.name
                    )));
                }
                WhenNeverWritten::SelectorCandidate {
                    selector: selector.index,
                    candidate: bound_surface_id("reads", reads)?,
                }
            }
            _ => {
                return Err(PyValueError::new_err(
                    "a previous view never written reads `clear`, or the candidate `reads` of \
                     `selector`; name one",
                ));
            }
        };
        self.recording
            .lock()
            .history_fallbacks
            .push(HistoryFallback {
                previous: previous.stand_in.clone(),
                reads: fallback,
            });
        Ok(())
    }

    /// An imported slot, which a frame fills with `import_frame`: a
    /// `"texture"`, a `"pixel_buffer"` or a `"storage_buffer"` as `kind`
    /// says, of `format`, for a storage buffer its element type, of at least
    /// `usage` for a texture and of `shape` for a storage buffer, passed to
    /// passes as a texture this declaration names.
    #[pyo3(signature = (name, kind, format, usage = Vec::new(), shape = Vec::new()))]
    fn imported(
        &self,
        python: Python<'_>,
        name: &str,
        kind: &str,
        format: &str,
        usage: Vec<String>,
        shape: Vec<u64>,
    ) -> PyResult<PythonPassListTexture> {
        self.refuse_once_closed()?;
        let named = self
            .list
            .get()
            .hold_an_imported_slot(python, name, kind, format, usage, shape)?;
        let mut recording = self.recording.lock();
        if !recording.imports.contains(&named.stand_in) {
            recording.imports.push(named.stand_in.clone());
        }
        Ok(named)
    }

    /// The texture the program exports through `ring`, of `width` by
    /// `height`, as `PassList.export` declares it.
    fn export(
        &self,
        python: Python<'_>,
        ring: &Bound<'_, PyAny>,
        width: u32,
        height: u32,
    ) -> PyResult<Py<PyAny>> {
        self.texture_held_by_the_engine(python, "export", (ring, width, height), None)
    }

    /// The texture the program exports through `ring`, of the program's
    /// extent shifted right by `shift`, following it as each frame sets it.
    #[pyo3(signature = (ring, shift = 0))]
    fn export_of_the_extent(
        &self,
        python: Python<'_>,
        ring: &Bound<'_, PyAny>,
        shift: u32,
    ) -> PyResult<Py<PyAny>> {
        let (width, height) = self.extent_following(shift, "an export")?;
        self.texture_held_by_the_engine(python, "export", (ring, width, height), Some(shift))
    }

    /// A transient, as `PassList.transient` declares it.
    #[pyo3(signature = (name, width, height, format, usage))]
    fn transient(
        &self,
        python: Python<'_>,
        name: &str,
        width: u32,
        height: u32,
        format: &str,
        usage: Vec<String>,
    ) -> PyResult<Py<PyAny>> {
        self.texture_held_by_the_engine(
            python,
            "transient",
            (name, width, height, format, usage),
            None,
        )
    }

    /// A transient of the program's extent shifted right by `shift`,
    /// following it as each frame sets it.
    #[pyo3(signature = (name, format, usage, shift = 0))]
    fn transient_of_the_extent(
        &self,
        python: Python<'_>,
        name: &str,
        format: &str,
        usage: Vec<String>,
        shift: u32,
    ) -> PyResult<Py<PyAny>> {
        let (width, height) = self.extent_following(shift, "a transient")?;
        self.texture_held_by_the_engine(
            python,
            "transient",
            (name, width, height, format, usage),
            Some(shift),
        )
    }

    /// The two views of a temporal history, as `PassList.temporal_history`
    /// declares them.
    #[pyo3(signature = (name, width, height, format, usage))]
    fn temporal_history(
        &self,
        python: Python<'_>,
        name: &str,
        width: u32,
        height: u32,
        format: &str,
        usage: Vec<String>,
    ) -> PyResult<Py<PyAny>> {
        self.texture_held_by_the_engine(
            python,
            "temporal_history",
            (name, width, height, format, usage),
            None,
        )
    }

    /// The two views of a temporal history of the program's extent shifted
    /// right by `shift`, following it as each frame sets it.
    #[pyo3(signature = (name, format, usage, shift = 0))]
    fn temporal_history_of_the_extent(
        &self,
        python: Python<'_>,
        name: &str,
        format: &str,
        usage: Vec<String>,
        shift: u32,
    ) -> PyResult<Py<PyAny>> {
        let (width, height) = self.extent_following(shift, "a temporal history")?;
        self.texture_held_by_the_engine(
            python,
            "temporal_history",
            (name, width, height, format, usage),
            Some(shift),
        )
    }
}

impl PythonFrameProgramDeclaration {
    /// What the list's builder `builder`, called with `arguments`, answers:
    /// a texture the engine holds, or the two views of a temporal history,
    /// each noted as named under the extent rule `shift`, the bits it
    /// shifts the program's extent right by, or `None` for a fixed extent,
    /// and each following the program's extent where `shift` names one.
    /// Refused for a texture named before under another extent rule.
    fn texture_held_by_the_engine<'py>(
        &self,
        python: Python<'py>,
        builder: &str,
        arguments: impl pyo3::call::PyCallArgs<'py>,
        shift: Option<u32>,
    ) -> PyResult<Py<PyAny>> {
        self.refuse_once_closed()?;
        let held = self.list.bind(python).call_method1(builder, arguments)?;
        let textures: Vec<Bound<'py, PyAny>> = match held.cast::<PythonPassListTexture>() {
            Ok(texture) => vec![texture.clone().into_any()],
            Err(_) => held.try_iter()?.collect::<PyResult<_>>()?,
        };
        for texture in &textures {
            let named = texture.cast::<PythonPassListTexture>()?.get();
            self.note_the_extent_rule(&named.stand_in, shift)?;
        }
        if let Some(shift) = shift {
            for texture in &textures {
                self.follow_the_extent(
                    python,
                    texture.cast::<PythonPassListTexture>()?.get(),
                    shift,
                )?;
            }
        }
        Ok(held.unbind())
    }
}
