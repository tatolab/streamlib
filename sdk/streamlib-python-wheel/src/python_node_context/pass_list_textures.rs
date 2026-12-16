// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures a pass list names that the engine holds rather than the node:
//! the frame of a node output pool the engine picks for a texture the list
//! exports, a transient, and the two textures of a temporal history.

use std::sync::atomic::{AtomicU64, Ordering};

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

/// What every stand-in begins with, so a stand-in is told from a surface id.
const STAND_IN_PREFIX: &str = "pass-list-texture:";

/// The number the next pass list made in this process is told apart by.
static NEXT_PASS_LIST_NUMBER: AtomicU64 = AtomicU64::new(0);

/// Which pass list declared a texture the engine holds for it: each list made
/// in this process is a list of its own, so a texture one list declared names
/// nothing in another, even one declaring a texture of the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PassListIdentity(u64);

impl PassListIdentity {
    /// The identity of a list made now, which no other list in this process
    /// shares.
    pub(crate) fn of_a_new_list() -> Self {
        Self(NEXT_PASS_LIST_NUMBER.fetch_add(1, Ordering::Relaxed))
    }

    /// The stand-in this list names the texture `named` by.
    pub(super) fn stand_in_of(self, named: std::fmt::Arguments<'_>) -> String {
        format!("{STAND_IN_PREFIX}{}:{named}", self.0)
    }
}

/// Whether `surface_id` is the stand-in of a texture some pass list declared,
/// rather than a surface id.
pub(crate) fn is_the_stand_in_of_a_pass_list_texture(surface_id: &str) -> bool {
    surface_id.starts_with(STAND_IN_PREFIX)
}

/// What the stand-in `stand_in` names the texture by within its list, its
/// kind and name, as `transient:<name>`; `None` for a surface id.
pub(crate) fn what_a_stand_in_names(stand_in: &str) -> Option<&str> {
    let (_, named) = stand_in.strip_prefix(STAND_IN_PREFIX)?.split_once(':')?;
    Some(named)
}

/// What the stand-in of a texture the engine holds under a name names, as
/// [`what_a_stand_in_names_as`] parses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StandInNamed<'stand_in> {
    /// A transient, by its name.
    Transient(&'stand_in str),
    /// One view of a temporal history, by the history's name.
    History {
        name: &'stand_in str,
        view: TemporalHistoryView,
    },
}

impl<'stand_in> StandInNamed<'stand_in> {
    /// The name the declaration gave the texture.
    pub(crate) fn name(&self) -> &'stand_in str {
        match self {
            Self::Transient(name) | Self::History { name, .. } => name,
        }
    }

    /// The texture as a refusal names it: `the transient `name``, `the
    /// temporal history `name``.
    pub(crate) fn as_a_refusal_names_it(&self) -> String {
        match self {
            Self::Transient(name) => format!("the transient `{name}`"),
            Self::History { name, .. } => format!("the temporal history `{name}`"),
        }
    }
}

/// What the stand-in `stand_in` names, where it is the stand-in of a
/// transient or a temporal history's view, as [`PythonPassListTexture`]
/// writes them; `None` for a surface id and any other stand-in.
pub(crate) fn what_a_stand_in_names_as(stand_in: &str) -> Option<StandInNamed<'_>> {
    let named = what_a_stand_in_names(stand_in)?;
    if let Some(name) = named.strip_prefix("transient:") {
        return Some(StandInNamed::Transient(name));
    }
    let (name, view) = named.strip_prefix("history:")?.rsplit_once(':')?;
    let view = [TemporalHistoryView::Previous, TemporalHistoryView::Current]
        .into_iter()
        .find(|known| known.stand_in_name() == view)?;
    Some(StandInNamed::History { name, view })
}

/// A texture one pass list names that the engine holds for it, passed to the
/// list's draws, dispatches and copies as a surface handle is: the frame it
/// exports through a node's output ring, which the engine picks as it runs
/// the list, a transient, or one texture of a temporal history. It names
/// nothing outside its list; once the list has run, `exported()` answers the
/// frame an export published.
#[pyclass(name = "PassListTexture", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonPassListTexture {
    /// What the list's passes name it by until the engine resolves it, unique
    /// to the list that declared it; never a surface id.
    pub(crate) stand_in: String,
    /// Which texture of a temporal history this is; `None` for any other.
    pub(crate) history_view: Option<TemporalHistoryView>,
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
    /// The name a stand-in calls this view by.
    pub(crate) fn stand_in_name(self) -> &'static str {
        match self {
            Self::Previous => "previous",
            Self::Current => "current",
        }
    }

    /// This view as the wire names it: `"current"`, or a previous view
    /// naming no value it reads when never written.
    fn wire_view<'py>(self, python: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        match self {
            Self::Current => Ok("current".into_pyobject(python)?.into_any()),
            Self::Previous => {
                let previous = PyDict::new(python);
                previous.set_item("previous", PyDict::new(python))?;
                Ok(previous.into_any())
            }
        }
    }
}

/// A fixed extent rule of `width` by `height`, as the wire carries one for a
/// texture the engine holds and for a draw's render area.
pub(crate) fn fixed_extent_rule_wire_entry<'py>(
    python: Python<'py>,
    width: u32,
    height: u32,
) -> PyResult<Bound<'py, PyDict>> {
    let extent = PyDict::new(python);
    extent.set_item("width", width)?;
    extent.set_item("height", height)?;
    let extent_rule = PyDict::new(python);
    extent_rule.set_item("fixed", extent)?;
    Ok(extent_rule)
}

/// An extent rule following the program's extent, each side shifted right
/// by `shift`, as the wire carries one for a texture the engine holds and
/// for a draw's render area.
pub(crate) fn of_the_extent_rule_wire_entry(
    python: Python<'_>,
    shift: u32,
) -> PyResult<Bound<'_, PyDict>> {
    let shifted = PyDict::new(python);
    shifted.set_item("shift", shift)?;
    let extent_rule = PyDict::new(python);
    extent_rule.set_item("of_the_extent", shifted)?;
    Ok(extent_rule)
}

/// The extent, format and usage a list declares a texture the engine holds
/// for it with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeclaredTextureOfAList {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: String,
    pub(crate) usage: Vec<String>,
}

impl DeclaredTextureOfAList {
    /// Set the declared shape on the wire's `resource`, as an export, a
    /// transient and a temporal history name it: the extent as a fixed
    /// extent rule, the format and the usage.
    fn write_the_shape_onto(
        &self,
        python: Python<'_>,
        resource: &Bound<'_, PyDict>,
    ) -> PyResult<()> {
        let shape = PyDict::new(python);
        shape.set_item(
            "extent_rule",
            fixed_extent_rule_wire_entry(python, self.width, self.height)?,
        )?;
        shape.set_item("format", &self.format)?;
        shape.set_item("usage", self.usage.clone())?;
        resource.set_item("shape", shape)
    }
}

/// One texture a list names that the engine holds for it: its stand-in, what
/// the list declared it as, the resource the wire names it by, and, for an
/// export, its pool.
pub(crate) struct TextureTheEngineHoldsForAList {
    pub(crate) stand_in: String,
    pub(crate) declared: DeclaredTextureOfAList,
    pub(crate) resource: Py<PyDict>,
    pub(crate) exported_through: Option<ExportedThroughAPool>,
    pub(crate) history_view: Option<TemporalHistoryView>,
    /// The kind of an imported slot, `"texture"`, `"pixel_buffer"` or
    /// `"storage_buffer"`; `None` for any other texture.
    pub(crate) imported_slot_kind: Option<String>,
    /// The shape of an imported storage buffer; empty for any other texture.
    pub(crate) imported_slot_shape: Vec<u64>,
}

impl TextureTheEngineHoldsForAList {
    /// The texture the list `declared_in` exports through the node output
    /// pool `output_pool_key`, which rotates through `rotation_depth` slots.
    pub(crate) fn exported(
        python: Python<'_>,
        declared_in: PassListIdentity,
        exported_through: ExportedThroughAPool,
        declared: DeclaredTextureOfAList,
    ) -> PyResult<Self> {
        let export = PyDict::new(python);
        export.set_item("output_pool_key", &exported_through.output_pool_key)?;
        export.set_item("rotation_depth", exported_through.rotation_depth)?;
        declared.write_the_shape_onto(python, &export)?;
        let resource = PyDict::new(python);
        resource.set_item("export", export)?;
        Ok(Self {
            stand_in: declared_in
                .stand_in_of(format_args!("export:{}", exported_through.output_pool_key)),
            declared,
            resource: resource.unbind(),
            exported_through: Some(exported_through),
            history_view: None,
            imported_slot_kind: None,
            imported_slot_shape: Vec::new(),
        })
    }

    /// A texture the engine holds for the node's lists under `name`, as the
    /// list `declared_in` names it: a transient where `history_view` is
    /// `None`, else that view of a temporal history. The engine knows it by
    /// `name` alone, the same every frame.
    pub(crate) fn held_under_a_name(
        python: Python<'_>,
        declared_in: PassListIdentity,
        name: &str,
        history_view: Option<TemporalHistoryView>,
        declared: DeclaredTextureOfAList,
    ) -> PyResult<Self> {
        if name.is_empty() {
            return Err(PyValueError::new_err(
                "a texture the engine holds for the node's lists is named, so each frame names \
                 the same one; give it a name",
            ));
        }
        let texture = PyDict::new(python);
        texture.set_item("name", name)?;
        declared.write_the_shape_onto(python, &texture)?;
        let resource = PyDict::new(python);
        let stand_in = match history_view {
            None => {
                resource.set_item("transient", texture)?;
                declared_in.stand_in_of(format_args!("transient:{name}"))
            }
            Some(view) => {
                texture.set_item("view", view.wire_view(python)?)?;
                resource.set_item("history", texture)?;
                declared_in.stand_in_of(format_args!("history:{name}:{}", view.stand_in_name()))
            }
        };
        Ok(Self {
            stand_in,
            declared,
            resource: resource.unbind(),
            exported_through: None,
            history_view,
            imported_slot_kind: None,
            imported_slot_shape: Vec::new(),
        })
    }

    /// The imported slot `name` of a frame program the list `declared_in`
    /// declares: a frame a tick names, a texture, a pixel buffer or a tensor
    /// storage buffer as `kind` says, of `format`, for a storage buffer its
    /// element type, of at least `usage` for a texture and of `shape` for a
    /// storage buffer. It holds no extent of
    /// its own, so it is named as of none.
    pub(crate) fn imported_slot(
        python: Python<'_>,
        declared_in: PassListIdentity,
        name: &str,
        kind: &str,
        format: &str,
        usage: Vec<String>,
        shape: Vec<u64>,
    ) -> PyResult<Self> {
        if !matches!(kind, "texture" | "pixel_buffer" | "storage_buffer") {
            return Err(PyValueError::new_err(format!(
                "an imported slot is a \"texture\", a \"pixel_buffer\" or a \"storage_buffer\", \
                 not {kind:?}"
            )));
        }
        let imported = PyDict::new(python);
        imported.set_item("kind", kind)?;
        imported.set_item("format", format)?;
        if !usage.is_empty() {
            imported.set_item("usage", usage.clone())?;
        }
        if !shape.is_empty() {
            imported.set_item("shape", shape.clone())?;
        }
        let resource = PyDict::new(python);
        resource.set_item("imported", imported)?;
        Ok(Self {
            stand_in: declared_in.stand_in_of(format_args!("imported:{name}")),
            declared: DeclaredTextureOfAList {
                width: 0,
                height: 0,
                format: format.to_owned(),
                usage,
            },
            resource: resource.unbind(),
            exported_through: None,
            history_view: None,
            imported_slot_kind: Some(kind.to_owned()),
            imported_slot_shape: shape,
        })
    }

    /// What the list's passes name this texture by.
    pub(crate) fn as_named_in_the_list(&self) -> PythonPassListTexture {
        PythonPassListTexture {
            stand_in: self.stand_in.clone(),
            history_view: self.history_view,
            width: self.declared.width,
            height: self.declared.height,
            format: self.declared.format.clone(),
        }
    }

    /// Whether `other` names the same texture as this, of the same shape
    /// and, for an imported slot, of the same kind and, for a storage
    /// buffer, the same element type and shape.
    pub(crate) fn is_declared_as(&self, other: &Self) -> bool {
        self.stand_in == other.stand_in
            && self.declared == other.declared
            && self.imported_slot_kind == other.imported_slot_kind
            && self.imported_slot_shape == other.imported_slot_shape
    }

    /// How a refusal names the imported storage-buffer shapes of this and
    /// `other` where they differ: ` (shape [..], then [..])`; empty where
    /// they agree.
    pub(crate) fn both_shapes_where_they_differ(&self, other: &Self) -> String {
        if self.imported_slot_shape == other.imported_slot_shape {
            return String::new();
        }
        format!(
            " (shape {:?}, then {:?})",
            self.imported_slot_shape, other.imported_slot_shape
        )
    }
}
