// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pyo3::prelude::*;
use pyo3::types::PyCapsule;

use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
use crate::python_helper_project_clock::{
    PythonProjectClockReading, PythonRenderSubmissionsReading, PythonTickOfARun,
    helper_project_clock_now_ns,
};
use crate::python_module_host_table::module_host_table_capsule_lending;
use crate::python_node_link_data_access::PythonNodeLinkDataAccess;

use super::background_work_reports::BackgroundWorkReports;
use super::gpu_context::{PythonGpuContextFullAccess, PythonGpuContextLimitedAccess};
use super::link_data_access::{PythonLinkInputDataReader, PythonLinkOutputDataWriter};
use super::store_scoped_to_this_node::PythonStoreScopedToThisNode;
use streamlib::sdk::node_interpreter::{
    NODE_INTERPRETER_NODE_NAME_ENVIRONMENT_VARIABLE,
    NODE_INTERPRETER_NODE_UUID_ENVIRONMENT_VARIABLE,
    NODE_INTERPRETER_PROJECT_DIRECTORY_ENVIRONMENT_VARIABLE,
    NODE_INTERPRETER_PROJECT_ID_ENVIRONMENT_VARIABLE, SURFACE_SHARE_CHANNEL_ENVIRONMENT_VARIABLE,
};
use streamlib_runtime_client_contract::local_api_wire_contract::NodeContentsRowOnTheWire;

/// The project and node a helper's node is, as its parent named them at spawn;
/// each is empty in a process no parent spawned.
#[derive(Clone)]
struct ProjectAndNodeTheHelperHosts {
    node_name: String,
    node_uuid: String,
    project_id: String,
    project_directory: String,
}

impl ProjectAndNodeTheHelperHosts {
    fn named_by_the_parent_at_spawn() -> Self {
        let named = |variable: &str| std::env::var(variable).unwrap_or_default();
        Self {
            node_name: named(NODE_INTERPRETER_NODE_NAME_ENVIRONMENT_VARIABLE),
            node_uuid: named(NODE_INTERPRETER_NODE_UUID_ENVIRONMENT_VARIABLE),
            project_id: named(NODE_INTERPRETER_PROJECT_ID_ENVIRONMENT_VARIABLE),
            project_directory: named(NODE_INTERPRETER_PROJECT_DIRECTORY_ENVIRONMENT_VARIABLE),
        }
    }

    fn asset_content_path(&self, asset: &str, from_project: Option<&str>) -> PyResult<String> {
        let uuid_named_by = |text: &str, what: &str| {
            uuid::Uuid::parse_str(text).map_err(|error| {
                pyo3::exceptions::PyValueError::new_err(format!(
                    "`{text}` is not {what} UUID: {error}"
                ))
            })
        };
        let asset = uuid_named_by(asset, "an asset")?;
        let project_directory = std::path::Path::new(&self.project_directory);
        let content_path = match from_project {
            None => streamlib_project_repository::the_file_of_an_asset(project_directory, asset),
            Some(from_project) => streamlib_project_repository::the_file_of_an_imported_asset(
                project_directory,
                uuid_named_by(from_project, "a project")?,
                asset,
            ),
        }
        .map_err(|refusal| pyo3::exceptions::PyLookupError::new_err(refusal.to_string()))?;
        Ok(content_path.to_string_lossy().into_owned())
    }
}

/// What a node said the last time it reported itself not ready: why, and the
/// size the runtime's transparent frames on its Image outputs take meanwhile.
#[derive(Clone, Debug, PartialEq, Eq)]
struct NodeNotReadyReport {
    reason: String,
    placeholder_image_width: u32,
    placeholder_image_height: u32,
}

/// The width of the transparent frames a not-ready node's Image outputs carry
/// when the node names none.
const NOT_READY_PLACEHOLDER_IMAGE_WIDTH_WHEN_THE_NODE_NAMES_NONE: u32 = 1920;
/// Their height when the node names none.
const NOT_READY_PLACEHOLDER_IMAGE_HEIGHT_WHEN_THE_NODE_NAMES_NONE: u32 = 1080;

/// Whether the node is ready, as it last reported on either view of its
/// context; `None` while it is.
type NodeNotReadyReportShared = Arc<parking_lot::Mutex<Option<NodeNotReadyReport>>>;

/// Note on the helper's loss-count board that the node spent `milliseconds` on what `name`
/// names, for the parent to show in `graph`'s metrics averaged over a second. With no board
/// open, as under a test harness, nothing reads it and nothing is noted.
fn record_a_node_timing(
    python: Python<'_>,
    link_data_access: &Py<PythonNodeLinkDataAccess>,
    name: &str,
    milliseconds: f64,
) -> PyResult<()> {
    let link_data_access = link_data_access.bind(python).get();
    let Some(board_writer) = link_data_access.loss_count_board_writer_of_this_helper() else {
        return Ok(());
    };
    board_writer
        .note_a_node_timing(name, milliseconds)
        .map_err(|refusal| pyo3::exceptions::PyValueError::new_err(refusal.to_string()))
}

/// Keep the node's not-ready report, refusing an empty reason or a side of zero pixels.
fn record_a_not_ready_report(
    not_ready_report: &NodeNotReadyReportShared,
    reason: String,
    image_width: Option<u32>,
    image_height: Option<u32>,
) -> PyResult<()> {
    if reason.is_empty() {
        return Err(pyo3::exceptions::PyValueError::new_err(
            "report_not_ready takes the reason the node is not ready, in words a person reads \
             on the node; it was empty",
        ));
    }
    if image_width == Some(0) || image_height == Some(0) {
        return Err(pyo3::exceptions::PyValueError::new_err(format!(
            "report_not_ready's placeholder image is {}x{}; each side is at least one pixel",
            image_width.unwrap_or(NOT_READY_PLACEHOLDER_IMAGE_WIDTH_WHEN_THE_NODE_NAMES_NONE),
            image_height.unwrap_or(NOT_READY_PLACEHOLDER_IMAGE_HEIGHT_WHEN_THE_NODE_NAMES_NONE),
        )));
    }
    *not_ready_report.lock() = Some(NodeNotReadyReport {
        reason,
        placeholder_image_width: image_width
            .unwrap_or(NOT_READY_PLACEHOLDER_IMAGE_WIDTH_WHEN_THE_NODE_NAMES_NONE),
        placeholder_image_height: image_height
            .unwrap_or(NOT_READY_PLACEHOLDER_IMAGE_HEIGHT_WHEN_THE_NODE_NAMES_NONE),
    });
    Ok(())
}

/// What a node last reported holding inside it, as the JSON rows the parent takes, and how many
/// reports it has made, so its helper sends each new report to the parent once.
#[derive(Debug, Default)]
struct NodeContentsReport {
    reports_made: u64,
    contents_json: Option<String>,
}

/// What the node holds inside it, as it last reported on either view of its context.
type NodeContentsReportShared = Arc<parking_lot::Mutex<NodeContentsReport>>;

/// The callable the node edits what it holds inside it with, as it last named one on either
/// view of its context; `None` for a node that edits no contents.
type NodeContentsEditorShared = Arc<parking_lot::Mutex<Option<Py<PyAny>>>>;

/// Keep the node's report of what it holds inside it, refusing rows of any other shape than
/// `{"path": str, "kind": str, "properties": dict}`.
fn record_a_contents_report(
    python: Python<'_>,
    contents_report: &NodeContentsReportShared,
    rows: Option<&Bound<'_, PyAny>>,
) -> PyResult<()> {
    let contents_json = match rows {
        None => None,
        Some(rows) => {
            let not_rows = |refusal: &dyn std::fmt::Display| {
                pyo3::exceptions::PyValueError::new_err(format!(
                    "report_contents takes a list of rows, each a dict of `path` and `kind` \
                     strings, an optional `properties` dict of JSON values and an optional \
                     `wired` dict naming, for each property a wire drives, its `input` and \
                     `element`: {refusal}"
                ))
            };
            let dumps_keywords = pyo3::types::PyDict::new(python);
            dumps_keywords.set_item("allow_nan", false)?;
            let rows_json: String = python
                .import("json")?
                .call_method("dumps", (rows,), Some(&dumps_keywords))
                .map_err(|refusal| not_rows(&refusal))?
                .extract()?;
            serde_json::from_str::<Vec<NodeContentsRowOnTheWire>>(&rows_json)
                .map_err(|refusal| not_rows(&refusal))?;
            Some(rows_json)
        }
    };
    let mut report = contents_report.lock();
    report.reports_made += 1;
    report.contents_json = contents_json;
    Ok(())
}

/// Keep `editor` as what edits the node's contents, refusing anything but a callable or `None`.
fn record_a_contents_editor(
    contents_editor: &NodeContentsEditorShared,
    editor: Option<Bound<'_, PyAny>>,
) -> PyResult<()> {
    if let Some(editor) = &editor
        && !editor.is_callable()
    {
        return Err(pyo3::exceptions::PyTypeError::new_err(
            "edit_contents_with takes a callable that edits the node's contents, or None",
        ));
    }
    let replaced = std::mem::replace(&mut *contents_editor.lock(), editor.map(Bound::unbind));
    // Dropped with the lock released, as the editor it replaces may name another as it goes.
    drop(replaced);
    Ok(())
}

#[pyclass(name = "RuntimeContextFullAccess", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonRuntimeContextFullAccess {
    runtime_id: String,
    node_run_id: String,
    project_and_node: ProjectAndNodeTheHelperHosts,
    link_input_data_reader: Py<PythonLinkInputDataReader>,
    link_output_data_writer: Py<PythonLinkOutputDataWriter>,
    gpu_limited_access_context: Py<PythonGpuContextLimitedAccess>,
    gpu_full_access_context: Py<PythonGpuContextFullAccess>,
    store_scoped_to_this_node: Py<PythonStoreScopedToThisNode>,
    link_data_access: Py<PythonNodeLinkDataAccess>,
    escalate_request_to_parent: Option<Py<PyAny>>,
    /// Set once the parent asks the node to stop, before its `stop` runs, and
    /// read by the native code a module host table was lent to.
    stop_requested_by_parent: Arc<AtomicBool>,
    /// Shared with the limited-access view derived from this one.
    not_ready_report: NodeNotReadyReportShared,
    /// Shared with the limited-access view derived from this one.
    contents_report: NodeContentsReportShared,
    /// Shared with the limited-access view derived from this one.
    contents_editor: NodeContentsEditorShared,
    /// Shared with the limited-access view derived from this one.
    background_work_reports: Arc<BackgroundWorkReports>,
}

/// The context a helper process hands its own node's privileged hooks.
///
/// `escalate_request_to_parent` is the bridge's blocking round trip and
/// `release_to_parent_without_waiting` its door for releases a drop owes;
/// with both and the surface-share socket the parent's env names, the GPU
/// surface works here — without any of them, GPU calls refuse by name.
#[pyfunction]
#[pyo3(signature = (link_data_access, runtime_id, node_id, escalate_request_to_parent = None, release_to_parent_without_waiting = None))]
pub(crate) fn open_runtime_context_full_access_for_helper_process(
    python: Python<'_>,
    link_data_access: &Bound<'_, PythonNodeLinkDataAccess>,
    runtime_id: String,
    node_id: String,
    escalate_request_to_parent: Option<&Bound<'_, PyAny>>,
    release_to_parent_without_waiting: Option<&Bound<'_, PyAny>>,
) -> PyResult<PythonRuntimeContextFullAccess> {
    let link_data_access = link_data_access.clone().unbind();
    let helper_process_exchange_client = match (
        escalate_request_to_parent,
        release_to_parent_without_waiting,
        std::env::var_os(SURFACE_SHARE_CHANNEL_ENVIRONMENT_VARIABLE),
    ) {
        (Some(requester), Some(releaser), Some(surface_share_channel_name)) => {
            Some(Arc::new(HelperProcessGpuExchangeClient::new(
                requester.clone().unbind(),
                releaser.clone().unbind(),
                surface_share_channel_name,
                streamlib_consumer_rhi::runtime_vulkan_device_uuid_named_at_spawn(),
                // Child-scoped, never the node's own runtime id — the
                // service's crash watchdog sweeps registrations by
                // runtime id, and this child's crash must sweep only
                // this child's adoptions.
                format!("helper:{node_id}"),
            )))
        }
        _ => None,
    };
    if let Some(gpu_exchange_client) = &helper_process_exchange_client {
        link_data_access
            .get()
            .note_the_gpu_exchange_client_of_this_helper(Arc::clone(gpu_exchange_client));
    }
    // Built before the reader, which carries it: a typed read offers this
    // very capability to whatever it constructs.
    let gpu_limited_access_context = Py::new(
        python,
        PythonGpuContextLimitedAccess::new_for_helper_process(
            helper_process_exchange_client.clone(),
        ),
    )?;
    Ok(PythonRuntimeContextFullAccess {
        runtime_id,
        node_run_id: node_id,
        project_and_node: ProjectAndNodeTheHelperHosts::named_by_the_parent_at_spawn(),
        link_input_data_reader: Py::new(
            python,
            PythonLinkInputDataReader {
                link_data_access: link_data_access.clone_ref(python),
                gpu_limited_access_context: gpu_limited_access_context.clone_ref(python),
                escalate_request_to_parent: escalate_request_to_parent
                    .map(|requester| requester.clone().unbind()),
            },
        )?,
        link_output_data_writer: Py::new(
            python,
            PythonLinkOutputDataWriter {
                link_data_access: link_data_access.clone_ref(python),
                gpu_limited_access_context: gpu_limited_access_context.clone_ref(python),
                escalate_request_to_parent: escalate_request_to_parent
                    .map(|requester| requester.clone().unbind()),
            },
        )?,
        gpu_limited_access_context,
        gpu_full_access_context: Py::new(
            python,
            PythonGpuContextFullAccess {
                helper_process_exchange_client,
            },
        )?,
        store_scoped_to_this_node: Py::new(
            python,
            PythonStoreScopedToThisNode {
                escalate_request_to_parent: escalate_request_to_parent
                    .map(|requester| requester.clone().unbind()),
            },
        )?,
        link_data_access,
        escalate_request_to_parent: escalate_request_to_parent
            .map(|requester| requester.clone().unbind()),
        stop_requested_by_parent: Arc::new(AtomicBool::new(false)),
        not_ready_report: NodeNotReadyReportShared::default(),
        contents_report: NodeContentsReportShared::default(),
        contents_editor: NodeContentsEditorShared::default(),
        background_work_reports: BackgroundWorkReports::told_through(
            escalate_request_to_parent.map(|requester| requester.clone().unbind()),
        ),
    })
}

/// The limited-access view of the same node — same links, same not-ready report.
///
/// A helper builds both views once and hands each hook the one its phase
/// calls for.
#[pyfunction]
pub(crate) fn limited_access_view_of_runtime_context_for_helper_process(
    python: Python<'_>,
    full_access_context: &Bound<'_, PythonRuntimeContextFullAccess>,
) -> PythonRuntimeContextLimitedAccess {
    let full_access_context = full_access_context.get();
    PythonRuntimeContextLimitedAccess {
        runtime_id: full_access_context.runtime_id.clone(),
        node_run_id: full_access_context.node_run_id.clone(),
        project_and_node: full_access_context.project_and_node.clone(),
        link_input_data_reader: full_access_context.link_input_data_reader.clone_ref(python),
        link_output_data_writer: full_access_context
            .link_output_data_writer
            .clone_ref(python),
        gpu_limited_access_context: full_access_context
            .gpu_limited_access_context
            .clone_ref(python),
        store_scoped_to_this_node: full_access_context
            .store_scoped_to_this_node
            .clone_ref(python),
        link_data_access: full_access_context.link_data_access.clone_ref(python),
        not_ready_report: Arc::clone(&full_access_context.not_ready_report),
        contents_report: Arc::clone(&full_access_context.contents_report),
        contents_editor: Arc::clone(&full_access_context.contents_editor),
        background_work_reports: Arc::clone(&full_access_context.background_work_reports),
    }
}

/// The callable the node edits what it holds inside it with, as it last named one with
/// `edit_contents_with`; `None` for a node that edits no contents.
#[pyfunction]
pub(crate) fn contents_editor_on_runtime_context(
    python: Python<'_>,
    full_access_context: &Bound<'_, PythonRuntimeContextFullAccess>,
) -> Option<Py<PyAny>> {
    full_access_context
        .get()
        .contents_editor
        .lock()
        .as_ref()
        .map(|editor| editor.clone_ref(python))
}

/// What the node last reported holding inside it, where it has reported since its
/// `reports_taken`th: `(reports made, the rows as JSON)`, the rows `None` after a report that took
/// them away. Asked at every frame, it hands the rows over only where they are new, as those of a
/// big scene are megabytes.
#[pyfunction]
pub(crate) fn contents_report_on_runtime_context<'py>(
    full_access_context: &Bound<'py, PythonRuntimeContextFullAccess>,
    reports_taken: u64,
) -> Option<(u64, Option<Bound<'py, pyo3::types::PyString>>)> {
    let report = full_access_context.get().contents_report.lock();
    (report.reports_made != reports_taken).then(|| {
        let rows = report.contents_json.as_deref();
        let python = full_access_context.py();
        let rows = rows.map(|rows| pyo3::types::PyString::new(python, rows));
        (report.reports_made, rows)
    })
}

/// What the node last reported on its context: `(reason, placeholder image
/// width, placeholder image height)` while it is not ready, `None` while it is.
#[pyfunction]
pub(crate) fn not_ready_report_on_runtime_context(
    full_access_context: &Bound<'_, PythonRuntimeContextFullAccess>,
) -> Option<(String, u32, u32)> {
    full_access_context
        .get()
        .not_ready_report
        .lock()
        .as_ref()
        .map(|report| {
            (
                report.reason.clone(),
                report.placeholder_image_width,
                report.placeholder_image_height,
            )
        })
}

/// Record on a helper's context whether the parent has asked the node to stop,
/// so native code its module host table was lent to winds down.
#[pyfunction]
pub(crate) fn note_stop_request_from_parent_on_runtime_context(
    full_access_context: &Bound<'_, PythonRuntimeContextFullAccess>,
    stop_requested: bool,
) {
    full_access_context
        .get()
        .stop_requested_by_parent
        .store(stop_requested, Ordering::Release);
}

/// Record on a helper's context the execution mode the parent runs the node
/// in, refusing a mode that drives `process()` from inputs lent to native code.
#[pyfunction]
pub(crate) fn note_execution_mode_from_parent_on_runtime_context(
    python: Python<'_>,
    full_access_context: &Bound<'_, PythonRuntimeContextFullAccess>,
    execution_mode: &str,
) -> PyResult<()> {
    full_access_context
        .get()
        .link_data_access
        .bind(python)
        .get()
        .note_whether_the_runtime_drives_process_from_inputs(execution_mode != "manual")
}

#[pymethods]
impl PythonRuntimeContextFullAccess {
    /// Project time now in nanoseconds, on the clock the node's project runs on.
    #[getter]
    fn time(&self) -> u64 {
        helper_project_clock_now_ns().max(0) as u64
    }

    /// Which clock the node's project runs on and where it stands.
    #[getter]
    fn project_clock(&self) -> PythonProjectClockReading {
        PythonProjectClockReading::now()
    }

    /// The tick this continuous run is for, with its exact time and `dt`;
    /// `None` outside a continuous run.
    #[getter]
    fn tick(&self) -> Option<PythonTickOfARun> {
        PythonTickOfARun::of_the_run_in_progress()
    }

    /// The GPU submissions of the project's renders as the engine last
    /// published them; `None` before the node's helper reads its project's
    /// clock board.
    #[getter]
    fn render_submissions(&self) -> Option<PythonRenderSubmissionsReading> {
        PythonRenderSubmissionsReading::now()
    }

    /// The reader the wheel's own hosts bind a node's input pins to; node
    /// code reads through its pins.
    #[getter(_link_input_data_reader)]
    fn link_input_data_reader(&self, python: Python<'_>) -> Py<PythonLinkInputDataReader> {
        self.link_input_data_reader.clone_ref(python)
    }

    /// The writer the wheel's own hosts bind a node's output pins to; node
    /// code writes through its pins.
    #[getter(_link_output_data_writer)]
    fn link_output_data_writer(&self, python: Python<'_>) -> Py<PythonLinkOutputDataWriter> {
        self.link_output_data_writer.clone_ref(python)
    }

    /// The values this node keeps in its project's store, by key.
    fn store(&self, python: Python<'_>) -> Py<PythonStoreScopedToThisNode> {
        self.store_scoped_to_this_node.clone_ref(python)
    }

    #[getter]
    fn gpu_limited_access(&self, python: Python<'_>) -> Py<PythonGpuContextLimitedAccess> {
        self.gpu_limited_access_context.clone_ref(python)
    }

    #[getter]
    fn gpu_full_access(&self, python: Python<'_>) -> Py<PythonGpuContextFullAccess> {
        self.gpu_full_access_context.clone_ref(python)
    }

    #[getter]
    fn runtime_id(&self) -> String {
        self.runtime_id.clone()
    }

    #[getter(node_id)]
    fn node_run_id(&self) -> String {
        self.node_run_id.clone()
    }

    #[getter]
    fn node_name(&self) -> String {
        self.project_and_node.node_name.clone()
    }

    #[getter]
    fn node_uuid(&self) -> String {
        self.project_and_node.node_uuid.clone()
    }

    #[getter]
    fn project_id(&self) -> String {
        self.project_and_node.project_id.clone()
    }

    #[getter]
    fn project_directory(&self) -> String {
        self.project_and_node.project_directory.clone()
    }

    /// Where the bytes of the asset `asset` sit, the project's own or with `from_project` the
    /// dependency's at its pin, to open and read but never write.
    #[pyo3(signature = (asset, from_project = None))]
    fn asset_content_path(&self, asset: &str, from_project: Option<&str>) -> PyResult<String> {
        self.project_and_node
            .asset_content_path(asset, from_project)
    }

    /// Report the node running but not ready, in `reason`'s words, in place of
    /// raising; `image_width` and `image_height` size the transparent frames
    /// its Image outputs carry meanwhile.
    #[pyo3(signature = (reason, *, image_width = None, image_height = None))]
    fn report_not_ready(
        &self,
        reason: String,
        image_width: Option<u32>,
        image_height: Option<u32>,
    ) -> PyResult<()> {
        record_a_not_ready_report(&self.not_ready_report, reason, image_width, image_height)
    }

    /// Report the node ready again after `report_not_ready`.
    fn report_ready(&self) {
        *self.not_ready_report.lock() = None;
    }

    /// Report that the node spent `milliseconds` on what `name` names, such as its frame or
    /// one pass of it. The graph shows each name's average over the last second in the
    /// node's metrics.
    #[pyo3(signature = (name, milliseconds))]
    fn report_timing(&self, python: Python<'_>, name: &str, milliseconds: f64) -> PyResult<()> {
        record_a_node_timing(python, &self.link_data_access, name, milliseconds)
    }

    /// Report the work `name` names under way in the background while the node runs, `share_done`
    /// of it done from 0 to 1, or `None` where the node can't tell.
    #[pyo3(signature = (name, *, share_done = None))]
    fn report_background_work(
        &self,
        python: Python<'_>,
        name: &str,
        share_done: Option<f64>,
    ) -> PyResult<()> {
        self.background_work_reports
            .report(python, |work| work.report_under_way(name, share_done))
    }

    /// Report the background work `name` names done.
    #[pyo3(signature = (name))]
    fn report_background_work_done(&self, python: Python<'_>, name: &str) -> PyResult<()> {
        self.background_work_reports
            .report(python, |work| work.report_done(name))
    }

    /// Report the background work `name` names failed, for `reason`.
    #[pyo3(signature = (name, reason))]
    fn report_background_work_failed(
        &self,
        python: Python<'_>,
        name: &str,
        reason: &str,
    ) -> PyResult<()> {
        self.background_work_reports
            .report(python, |work| work.report_failed(name, reason))
    }

    /// Report what the node holds inside it, such as a scene's prims: a list of rows, each
    /// `{"path": "/World/Chair", "kind": "Xform", "properties": {"translate": [1, 0, 0]}}`,
    /// parents before their children. The graph shows them on the node until the next report;
    /// `None` takes them away.
    #[pyo3(signature = (rows))]
    fn report_contents(&self, python: Python<'_>, rows: Option<Bound<'_, PyAny>>) -> PyResult<()> {
        record_a_contents_report(python, &self.contents_report, rows.as_ref())
    }

    /// Name `editor` as what edits the node's contents when a client asks: called with the
    /// edit, a dict, between two runs of the node, it answers the new value of the one input it
    /// keeps the edit in, as `{input: value}`, or raises to refuse it. `None` edits none.
    #[pyo3(signature = (editor))]
    fn edit_contents_with(&self, editor: Option<Bound<'_, PyAny>>) -> PyResult<()> {
        record_a_contents_editor(&self.contents_editor, editor)
    }

    /// Lend `output_ports` and `input_ports` to the node's native code, and
    /// hand back the module host table it reaches them through, as a capsule
    /// `tatolab-module-sdk` reads.
    ///
    /// Python's own writes to a lent output port, and reads of a lent input
    /// port, are refused by name from here on.
    #[pyo3(signature = (*, output_ports = Vec::new(), input_ports = Vec::new()))]
    fn open_module_host_table<'py>(
        &self,
        python: Python<'py>,
        output_ports: Vec<String>,
        input_ports: Vec<String>,
    ) -> PyResult<Bound<'py, PyCapsule>> {
        let data_plane = self
            .link_data_access
            .get()
            .lend_ports_to_native_code(&input_ports, &output_ports)?;
        module_host_table_capsule_lending(
            python,
            data_plane,
            &self.node_run_id,
            &self.runtime_id,
            self.escalate_request_to_parent
                .as_ref()
                .map(|requester| requester.clone_ref(python)),
            Arc::clone(&self.stop_requested_by_parent),
            self.gpu_full_access_context
                .get()
                .helper_process_exchange_client
                .clone(),
        )
    }
}

/// Restricted runtime context passed to `process`.
///
/// `gpu_full_access` is deliberately absent — reaching for it raises
/// `AttributeError`, mirroring the Rust capability split.
#[pyclass(name = "RuntimeContextLimitedAccess", module = "tatolab.sdk", frozen)]
pub(crate) struct PythonRuntimeContextLimitedAccess {
    runtime_id: String,
    node_run_id: String,
    project_and_node: ProjectAndNodeTheHelperHosts,
    link_input_data_reader: Py<PythonLinkInputDataReader>,
    link_output_data_writer: Py<PythonLinkOutputDataWriter>,
    gpu_limited_access_context: Py<PythonGpuContextLimitedAccess>,
    store_scoped_to_this_node: Py<PythonStoreScopedToThisNode>,
    /// The helper's link data access, shared with the full-access view this one was derived
    /// from: where the node's timings are noted on its loss-count board.
    link_data_access: Py<PythonNodeLinkDataAccess>,
    /// Shared with the full-access view this one was derived from.
    not_ready_report: NodeNotReadyReportShared,
    /// Shared with the full-access view this one was derived from.
    contents_report: NodeContentsReportShared,
    /// Shared with the full-access view this one was derived from.
    contents_editor: NodeContentsEditorShared,
    /// Shared with the full-access view this one was derived from.
    background_work_reports: Arc<BackgroundWorkReports>,
}

#[pymethods]
impl PythonRuntimeContextLimitedAccess {
    /// Project time now in nanoseconds, on the clock the node's project runs on.
    #[getter]
    fn time(&self) -> u64 {
        helper_project_clock_now_ns().max(0) as u64
    }

    /// Which clock the node's project runs on and where it stands.
    #[getter]
    fn project_clock(&self) -> PythonProjectClockReading {
        PythonProjectClockReading::now()
    }

    /// The tick this continuous run is for, with its exact time and `dt`;
    /// `None` outside a continuous run.
    #[getter]
    fn tick(&self) -> Option<PythonTickOfARun> {
        PythonTickOfARun::of_the_run_in_progress()
    }

    /// The GPU submissions of the project's renders as the engine last
    /// published them; `None` before the node's helper reads its project's
    /// clock board.
    #[getter]
    fn render_submissions(&self) -> Option<PythonRenderSubmissionsReading> {
        PythonRenderSubmissionsReading::now()
    }

    /// The reader the wheel's own hosts bind a node's input pins to; node
    /// code reads through its pins.
    #[getter(_link_input_data_reader)]
    fn link_input_data_reader(&self, python: Python<'_>) -> Py<PythonLinkInputDataReader> {
        self.link_input_data_reader.clone_ref(python)
    }

    /// The writer the wheel's own hosts bind a node's output pins to; node
    /// code writes through its pins.
    #[getter(_link_output_data_writer)]
    fn link_output_data_writer(&self, python: Python<'_>) -> Py<PythonLinkOutputDataWriter> {
        self.link_output_data_writer.clone_ref(python)
    }

    /// The values this node keeps in its project's store, by key.
    fn store(&self, python: Python<'_>) -> Py<PythonStoreScopedToThisNode> {
        self.store_scoped_to_this_node.clone_ref(python)
    }

    #[getter]
    fn gpu_limited_access(&self, python: Python<'_>) -> Py<PythonGpuContextLimitedAccess> {
        self.gpu_limited_access_context.clone_ref(python)
    }

    #[getter]
    fn runtime_id(&self) -> String {
        self.runtime_id.clone()
    }

    #[getter(node_id)]
    fn node_run_id(&self) -> String {
        self.node_run_id.clone()
    }

    #[getter]
    fn node_name(&self) -> String {
        self.project_and_node.node_name.clone()
    }

    #[getter]
    fn node_uuid(&self) -> String {
        self.project_and_node.node_uuid.clone()
    }

    #[getter]
    fn project_id(&self) -> String {
        self.project_and_node.project_id.clone()
    }

    #[getter]
    fn project_directory(&self) -> String {
        self.project_and_node.project_directory.clone()
    }

    /// Where the bytes of the asset `asset` sit, the project's own or with `from_project` the
    /// dependency's at its pin, to open and read but never write.
    #[pyo3(signature = (asset, from_project = None))]
    fn asset_content_path(&self, asset: &str, from_project: Option<&str>) -> PyResult<String> {
        self.project_and_node
            .asset_content_path(asset, from_project)
    }

    /// Report the node running but not ready, in `reason`'s words, in place of
    /// raising; `image_width` and `image_height` size the transparent frames
    /// its Image outputs carry meanwhile.
    #[pyo3(signature = (reason, *, image_width = None, image_height = None))]
    fn report_not_ready(
        &self,
        reason: String,
        image_width: Option<u32>,
        image_height: Option<u32>,
    ) -> PyResult<()> {
        record_a_not_ready_report(&self.not_ready_report, reason, image_width, image_height)
    }

    /// Report the node ready again after `report_not_ready`.
    fn report_ready(&self) {
        *self.not_ready_report.lock() = None;
    }

    /// Report that the node spent `milliseconds` on what `name` names, such as its frame or
    /// one pass of it. The graph shows each name's average over the last second in the
    /// node's metrics.
    #[pyo3(signature = (name, milliseconds))]
    fn report_timing(&self, python: Python<'_>, name: &str, milliseconds: f64) -> PyResult<()> {
        record_a_node_timing(python, &self.link_data_access, name, milliseconds)
    }

    /// Report the work `name` names under way in the background while the node runs, `share_done`
    /// of it done from 0 to 1, or `None` where the node can't tell.
    #[pyo3(signature = (name, *, share_done = None))]
    fn report_background_work(
        &self,
        python: Python<'_>,
        name: &str,
        share_done: Option<f64>,
    ) -> PyResult<()> {
        self.background_work_reports
            .report(python, |work| work.report_under_way(name, share_done))
    }

    /// Report the background work `name` names done.
    #[pyo3(signature = (name))]
    fn report_background_work_done(&self, python: Python<'_>, name: &str) -> PyResult<()> {
        self.background_work_reports
            .report(python, |work| work.report_done(name))
    }

    /// Report the background work `name` names failed, for `reason`.
    #[pyo3(signature = (name, reason))]
    fn report_background_work_failed(
        &self,
        python: Python<'_>,
        name: &str,
        reason: &str,
    ) -> PyResult<()> {
        self.background_work_reports
            .report(python, |work| work.report_failed(name, reason))
    }

    /// Report what the node holds inside it, such as a scene's prims: a list of rows, each
    /// `{"path": "/World/Chair", "kind": "Xform", "properties": {"translate": [1, 0, 0]}}`,
    /// parents before their children. The graph shows them on the node until the next report;
    /// `None` takes them away.
    #[pyo3(signature = (rows))]
    fn report_contents(&self, python: Python<'_>, rows: Option<Bound<'_, PyAny>>) -> PyResult<()> {
        record_a_contents_report(python, &self.contents_report, rows.as_ref())
    }

    /// Name `editor` as what edits the node's contents when a client asks: called with the
    /// edit, a dict, between two runs of the node, it answers the new value of the one input it
    /// keeps the edit in, as `{input: value}`, or raises to refuse it. `None` edits none.
    #[pyo3(signature = (editor))]
    fn edit_contents_with(&self, editor: Option<Bound<'_, PyAny>>) -> PyResult<()> {
        record_a_contents_editor(&self.contents_editor, editor)
    }
}
