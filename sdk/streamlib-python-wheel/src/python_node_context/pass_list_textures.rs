// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures a pass list names that the engine holds rather than the node:
//! the frame of a node output pool the engine picks for a texture the list
//! exports, a transient, and the two textures of a temporal history.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

/// A texture one pass list names that the engine holds for it, passed to the
/// list's draws, dispatches and copies as a surface handle is: the frame it
/// exports through a node's output ring, which the engine picks as it runs
/// the list, a transient, or one texture of a temporal history. It names
/// nothing outside its list; once the list has run, `exported()` answers the
/// frame an export published.
#[pyclass(name = "PassListTexture", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonPassListTexture {
    /// What the list's passes name it by until the engine resolves it; never
    /// a surface id.
    pub(crate) stand_in: String,
    width: u32,
    height: u32,
    format: String,
}

#[pymethods]
impl PythonPassListTexture {
    #[getter]
    fn width(&self) -> u32 {
        self.width
    }

    #[getter]
    fn height(&self) -> u32 {
        self.height
    }

    #[getter]
    fn format(&self) -> &str {
        &self.format
    }
}

/// The node output pool an export publishes through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExportedThroughAPool {
    pub(crate) output_pool_key: String,
    pub(crate) rotation_depth: u32,
}

/// Which texture of a temporal history a list names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TemporalHistoryView {
    /// The texture the frame before wrote, which this frame reads.
    Previous,
    /// The texture this frame writes.
    Current,
}

impl TemporalHistoryView {
    /// The name the wire calls this view by.
    pub(crate) fn as_wire_name(self) -> &'static str {
        match self {
            Self::Previous => "previous",
            Self::Current => "current",
        }
    }
}

/// One texture a list names that the engine holds for it: its stand-in, the
/// resource the wire names it by, and, for an export, its pool.
pub(crate) struct TextureTheEngineHoldsForAList {
    pub(crate) stand_in: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: String,
    pub(crate) usage: Vec<String>,
    pub(crate) resource: Py<PyDict>,
    pub(crate) exported_through: Option<ExportedThroughAPool>,
}

impl TextureTheEngineHoldsForAList {
    /// The texture the list exports through the node output pool
    /// `output_pool_key`, which rotates through `rotation_depth` slots.
    pub(crate) fn exported(
        python: Python<'_>,
        exported_through: ExportedThroughAPool,
        width: u32,
        height: u32,
        format: &str,
        usage: Vec<String>,
    ) -> PyResult<Self> {
        let export = PyDict::new(python);
        export.set_item("output_pool_key", &exported_through.output_pool_key)?;
        export.set_item("rotation_depth", exported_through.rotation_depth)?;
        export.set_item("width", width)?;
        export.set_item("height", height)?;
        export.set_item("format", format)?;
        export.set_item("usage", usage.clone())?;
        let resource = PyDict::new(python);
        resource.set_item("export", export)?;
        Ok(Self {
            stand_in: format!("pass-list-export:{}", exported_through.output_pool_key),
            width,
            height,
            format: format.to_owned(),
            usage,
            resource: resource.unbind(),
            exported_through: Some(exported_through),
        })
    }

    /// A texture the engine holds for the node's lists under `name`: a
    /// transient where `history_view` is `None`, else that view of a temporal
    /// history.
    pub(crate) fn held_under_a_name(
        python: Python<'_>,
        name: &str,
        history_view: Option<TemporalHistoryView>,
        width: u32,
        height: u32,
        format: &str,
        usage: Vec<String>,
    ) -> PyResult<Self> {
        if name.is_empty() {
            return Err(PyValueError::new_err(
                "a texture the engine holds for the node's lists is named, so each frame names \
                 the same one; give it a name",
            ));
        }
        let texture = PyDict::new(python);
        texture.set_item("name", name)?;
        texture.set_item("width", width)?;
        texture.set_item("height", height)?;
        texture.set_item("format", format)?;
        texture.set_item("usage", usage.clone())?;
        let resource = PyDict::new(python);
        let stand_in = match history_view {
            None => {
                resource.set_item("transient", texture)?;
                format!("pass-list-transient:{name}")
            }
            Some(view) => {
                let view = view.as_wire_name();
                texture.set_item("view", view)?;
                resource.set_item("history", texture)?;
                format!("pass-list-history:{name}:{view}")
            }
        };
        Ok(Self {
            stand_in,
            width,
            height,
            format: format.to_owned(),
            usage,
            resource: resource.unbind(),
            exported_through: None,
        })
    }

    /// What the list's passes name this texture by.
    pub(crate) fn as_named_in_the_list(&self) -> PythonPassListTexture {
        PythonPassListTexture {
            stand_in: self.stand_in.clone(),
            width: self.width,
            height: self.height,
            format: self.format.clone(),
        }
    }

    /// Whether `other` names the same texture as this, of the same shape.
    pub(crate) fn is_declared_as(&self, other: &Self) -> bool {
        self.stand_in == other.stand_in
            && (self.width, self.height, &self.format, &self.usage)
                == (other.width, other.height, &other.format, &other.usage)
    }
}
