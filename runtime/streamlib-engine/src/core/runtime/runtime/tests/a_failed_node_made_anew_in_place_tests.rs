// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A failed node of a playing stream is made anew where it stands, while every other node keeps
//! running: at once when an input of it changes, and by the runtime itself, after a wait, when
//! its cause lies outside the graph and has passed.

use std::collections::HashMap;
use std::sync::Once;

use serde_json::{Map, Value, json};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticKindOnTheWire, DiagnosticOnTheWire, DiagnosticRecoveryOnTheWire,
};
use uuid::Uuid;

use super::*;
use crate::core::context::{RuntimeContextFullAccess, RuntimeContextLimitedAccess};
use crate::core::error::{DeviceRefusal, WhyTheDeviceRefused};
use crate::core::descriptors::{
    NodeClassImportPath, NodeClassShortName, NodeDescriptor, NodeInputMode, PinDeclaration,
    PinType, PortDescriptor,
};
use crate::core::execution::{ExecutionConfig, ProcessExecution};
use crate::core::graph::{GraphNode, NodeRunId};
use crate::core::nodes::{DynGeneratedNode, NODE_REGISTRY, NodeSpec};
use crate::core::runtime::streams_loaded_in_this_runtime::live_graph_reconciled_to_a_graph_document::LinksAReconcileMakes;

/// The input naming the stub device a [`NodeOnAStubDevice`] opens; a negative number names none.
const THE_DEVICE_INPUT: &str = "device";

/// How long a test waits for a failed node to run again: the wait for a node that stopped
/// answering to be taken as stopped, the runtime's first wait before it makes it anew, and room.
const RUNS_AGAIN_WITHIN: Duration = Duration::from_secs(30);

/// Each setup a [`NodeOnAStubDevice`] ran, by node.
static SETUPS_RUN: Mutex<Vec<Uuid>> = Mutex::new(Vec::new());

/// How a node's stub device misbehaves, until a test clears it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StubDevice {
    /// It stops answering, as a helper process that stopped answering the engine does: a cause
    /// outside the graph.
    NotAnswering,
    /// It refuses the node's setup, whatever the node holds.
    RefusingTheSetup,
    /// It is busy, open in another app, as a camera another app holds is.
    Busy,
}

/// How each node's stub device misbehaves; a node not here has one that answers.
static STUB_DEVICES: Mutex<Vec<(Uuid, StubDevice)>> = Mutex::new(Vec::new());

/// Whether the stub device of the node `node_uuid` misbehaves as `how`.
fn the_stub_device_of(node_uuid: Uuid, how: StubDevice) -> bool {
    STUB_DEVICES.lock().contains(&(node_uuid, how))
}

/// A node that opens the stub device its `device` input names at setup, refusing a negative one
/// and one whose stub device refuses it or is busy, and reads as failed unrecoverably while its
/// stub device stops answering.
struct NodeOnAStubDevice {
    node_uuid: Uuid,
    descriptor: NodeDescriptor,
    device: i64,
}

impl DynGeneratedNode for NodeOnAStubDevice {
    fn __generated_setup(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        SETUPS_RUN.lock().push(self.node_uuid);
        if the_stub_device_of(self.node_uuid, StubDevice::Busy) {
            return Err(Error::DeviceRefused(DeviceRefusal::new(
                WhyTheDeviceRefused::Busy,
                "the stub device is open in another app",
            )));
        }
        if the_stub_device_of(self.node_uuid, StubDevice::RefusingTheSetup) {
            return Err(Error::Configuration(
                "the stub device refused the node".to_owned(),
            ));
        }
        if self.device < 0 {
            return Err(Error::Configuration(format!(
                "no stub device is numbered {}",
                self.device
            )));
        }
        Ok(())
    }

    fn __generated_teardown(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn __generated_on_pause(&mut self, _ctx: &RuntimeContextLimitedAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn __generated_on_resume(&mut self, _ctx: &RuntimeContextLimitedAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn process(&mut self, _ctx: &RuntimeContextLimitedAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn start(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn stop(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn name(&self) -> &str {
        "NodeOnAStubDevice"
    }

    fn descriptor(&self) -> Option<NodeDescriptor> {
        Some(self.descriptor.clone())
    }

    fn has_failed_unrecoverably(&self) -> bool {
        the_stub_device_of(self.node_uuid, StubDevice::NotAnswering)
    }

    fn execution_config(&self) -> ExecutionConfig {
        ExecutionConfig::new(ProcessExecution::Manual)
    }

    fn has_iceoryx2_outputs(&self) -> bool {
        false
    }

    fn has_iceoryx2_inputs(&self) -> bool {
        false
    }

    fn set_iceoryx2_resources(
        &mut self,
        _output_writer: Option<crate::iceoryx2::OutputWriter>,
        _input_mailboxes: Option<crate::iceoryx2::InputMailboxes>,
    ) -> Result<()> {
        Ok(())
    }

    fn iceoryx2_output_writer_inner(&self) -> Option<Arc<crate::iceoryx2::OutputWriterInner>> {
        None
    }

    fn iceoryx2_input_mailboxes_inner(&self) -> Option<Arc<crate::iceoryx2::InputMailboxesInner>> {
        None
    }

    fn set_unlinked_input_values(&mut self, input_values: &Map<String, Value>) -> Result<()> {
        if let Some(device) = input_values.get(THE_DEVICE_INPUT).and_then(Value::as_i64) {
            self.device = device;
        }
        Ok(())
    }

    fn to_runtime_json(&self) -> Value {
        Value::Null
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn the_node_type_on_a_stub_device() -> NodeClassImportPath {
    NodeClassImportPath::new(format!("{}::NodeOnAStubDevice", module_path!()))
        .expect("a module path and a type name make an import path")
}

/// Register [`NodeOnAStubDevice`]'s type once per process.
fn register_the_node_type_on_a_stub_device_once() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        let mut descriptor = NodeDescriptor::new(
            NodeClassShortName::new("NodeOnAStubDevice").expect("a type name is a short name"),
            the_node_type_on_a_stub_device(),
            "a node that opens a stub device at setup",
        );
        descriptor.inputs = vec![
            PortDescriptor::new(
                THE_DEVICE_INPUT,
                THE_DEVICE_INPUT,
                true,
                PinDeclaration::exactly(PinType::Integer { exact_size: None }),
            )
            .with_input_mode(NodeInputMode::HandedToItsNode),
        ];
        let described = descriptor.clone();
        NODE_REGISTRY
            .register_with_a_constructor_for_a_test(
                descriptor,
                Box::new(move |node: &GraphNode| {
                    Ok(Box::new(NodeOnAStubDevice {
                        node_uuid: node.node_uuid,
                        descriptor: described.clone(),
                        device: 0,
                    }))
                }),
            )
            .expect("register the node type on a stub device");
    });
}

/// A playing stream of three nodes on stub devices, the first opening `first_device`.
struct ThreeNodesOnStubDevices {
    runner: Arc<Runner>,
    stream: Arc<LoadedStreamInThisRuntime>,
    _project_directory: tempfile::TempDir,
    failing: (Uuid, NodeRunId),
    others: Vec<(Uuid, NodeRunId)>,
}

impl ThreeNodesOnStubDevices {
    /// Load and play the stream, the first node opening `first_device`, misbehaving as
    /// `misbehaving` says, and the others devices that answer.
    fn played(first_device: i64, misbehaving: Option<StubDevice>) -> Self {
        register_the_node_type_on_a_stub_device_once();
        let project_directory = a_project_directory_this_test_owns();
        let runner = Runner::new().expect("Runner::new");
        let stream = an_empty_stream_loaded_into(&runner, project_directory.path(), "stub");
        let add = |device: i64| {
            let node_uuid = Uuid::new_v4();
            let node_run_id = stream
                .add_node(
                    NodeSpec::new(
                        the_node_type_on_a_stub_device(),
                        json!({ THE_DEVICE_INPUT: device }),
                    )
                    .with_node_uuid(node_uuid),
                )
                .expect("the node is added");
            (node_uuid, node_run_id)
        };
        let failing = add(first_device);
        let others = vec![add(1), add(2)];
        if let Some(how) = misbehaving {
            STUB_DEVICES.lock().push((failing.0, how));
        }
        stream
            .start()
            .expect("a stream starts whatever its nodes do");
        Self {
            runner,
            stream,
            _project_directory: project_directory,
            failing,
            others,
        }
    }

    /// Clear what the failing node's stub device does, so it answers.
    fn free_the_failing_device(&self) {
        STUB_DEVICES
            .lock()
            .retain(|(node_uuid, _)| *node_uuid != self.failing.0);
    }

    /// How many setups each other node ran.
    fn the_setups_of_the_others(&self) -> Vec<usize> {
        self.others
            .iter()
            .map(|(node_uuid, _)| setups_run_by(*node_uuid))
            .collect()
    }

    /// Each node's node run id, and how many setups each other node ran once each ran its first:
    /// what a node made anew in place alone leaves as it was.
    fn what_a_make_anew_alone_keeps(&self) -> (HashMap<Uuid, NodeRunId>, Vec<usize>) {
        let deadline = Instant::now() + A_STREAM_ENDS_WITHIN;
        let setups = loop {
            let setups = self.the_setups_of_the_others();
            if setups.iter().all(|setups| *setups > 0) || Instant::now() >= deadline {
                break setups;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        (self.the_node_run_id_of_each_node(), setups)
    }

    /// Assert the failed node runs again within [`RUNS_AGAIN_WITHIN`], made anew where it stands:
    /// every node keeps its node run id and no other node is set up again since `before`. The
    /// engine is shut down before the asserts, so a failed one leaves no stream running.
    fn assert_made_anew_in_place_alone(
        self,
        before: (HashMap<Uuid, NodeRunId>, Vec<usize>),
        what_never_ran_again: &str,
    ) {
        let runs_again = self.every_node_runs_again_within(RUNS_AGAIN_WITHIN);
        let node_run_ids_after = self.the_node_run_id_of_each_node();
        let setups_of_the_others_after = self.the_setups_of_the_others();
        self.shut_down();
        assert!(runs_again, "{what_never_ran_again} never ran again");
        assert_eq!(node_run_ids_after, before.0);
        assert_eq!(
            setups_of_the_others_after, before.1,
            "no other node is set up again"
        );
    }

    /// The node run id of each node by its UUID, as the graph holds it now.
    fn the_node_run_id_of_each_node(&self) -> HashMap<Uuid, NodeRunId> {
        self.stream.compiler.scope_reading(|graph| {
            graph
                .traversal()
                .v(())
                .iter()
                .map(|node| (node.node_uuid, node.id.clone()))
                .collect()
        })
    }

    /// The one diagnostic the stream's nodes answer once one is answered, within `within`.
    fn the_diagnostic_once_answered(&self, within: Duration) -> Option<DiagnosticOnTheWire> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(diagnostic) = self.stream.diagnostics_of_its_nodes().into_iter().next() {
                return Some(diagnostic);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Wait, within `within`, until no node answers a diagnostic and every node runs.
    fn every_node_runs_again_within(&self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        loop {
            if self.stream.diagnostics_of_its_nodes().is_empty()
                && self
                    .stream
                    .wait_until_every_node_is_running(Duration::from_millis(10))
                    .is_ok()
            {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The graph document of the stream's live graph as it stands: each node with its saved
    /// values, and no link.
    fn the_graph_document_of_the_live_graph(&self) -> Value {
        let nodes: Vec<Value> = self
            .stream
            .the_live_nodes()
            .into_iter()
            .map(|node| {
                json!({
                    "id": node.node_uuid.to_string(),
                    "name": node.display_name,
                    "type": node.node_type.as_str(),
                    "input_values": node.input_values,
                })
            })
            .collect();
        json!({ "nodes": nodes, "links": [] })
    }

    fn shut_down(self) {
        self.runner.shut_down().expect("the engine shuts down");
    }
}

/// How many setups the node `node_uuid` ran.
fn setups_run_by(node_uuid: Uuid) -> usize {
    SETUPS_RUN
        .lock()
        .iter()
        .filter(|set_up| **set_up == node_uuid)
        .count()
}

/// A node that failed on a bad input value runs again as soon as the value is changed, made anew
/// where it stands: no other node is set up again, and every node keeps its node run id.
///
/// Mental-revert: without the make-anew on an input change the node stays failed, as
/// `node_setup_refused`, until the stream is stopped and played again.
#[test]
#[serial]
fn a_node_failed_on_a_bad_value_runs_again_once_the_value_changes() {
    let played = ThreeNodesOnStubDevices::played(-1, None);
    let failure = played
        .the_diagnostic_once_answered(A_STREAM_ENDS_WITHIN)
        .expect("the node opening no device fails");
    assert_eq!(failure.kind, DiagnosticKindOnTheWire::NodeSetupRefused);
    assert_eq!(failure.recovery, DiagnosticRecoveryOnTheWire::ChangeAnInput);
    let before = played.what_a_make_anew_alone_keeps();

    played
        .stream
        .set_pin_value(&played.failing.1, THE_DEVICE_INPUT, None, Some(json!(3)))
        .expect("the device is set on the failed node");

    let failing = played.failing.0;
    played.assert_made_anew_in_place_alone(before, "the node failed on a bad value");
    assert_eq!(
        setups_run_by(failing),
        2,
        "the failed node is set up anew once"
    );
}

/// A node whose stub device stopped answering, a cause outside the graph, is made anew by the
/// runtime itself once the device answers again, with no stop, no edit and no other node set up
/// again; every node keeps its node run id.
///
/// Mental-revert: without the runtime's retry the node stays failed, as
/// `helper_process_stopped_answering`, until the stream is stopped and played again.
#[test]
#[serial]
fn a_node_whose_stub_device_stopped_answering_runs_again_once_it_answers() {
    let played = ThreeNodesOnStubDevices::played(0, Some(StubDevice::NotAnswering));
    let failure = played
        .the_diagnostic_once_answered(RUNS_AGAIN_WITHIN)
        .expect("the node whose device stopped answering fails");
    assert_eq!(
        failure.kind,
        DiagnosticKindOnTheWire::HelperProcessStoppedAnswering
    );
    assert_eq!(
        failure.recovery,
        DiagnosticRecoveryOnTheWire::WaitWhileTheRuntimeRetries
    );
    let before = played.what_a_make_anew_alone_keeps();

    played.free_the_failing_device();

    played.assert_made_anew_in_place_alone(before, "the node whose device answers again");
}

/// A reload that keeps a failed node, its document unchanged, makes it anew in place, so a cause
/// fixed outside the graph is tried again with no stop; no other node is set up again, and every
/// node keeps its node run id.
///
/// Mental-revert: a reconcile keeps a node by its UUID and type, so without the make-anew a kept
/// failed node stays failed through the reload.
#[test]
#[serial]
fn a_reload_keeping_a_failed_node_makes_it_anew() {
    let played = ThreeNodesOnStubDevices::played(0, Some(StubDevice::RefusingTheSetup));
    let failure = played
        .the_diagnostic_once_answered(A_STREAM_ENDS_WITHIN)
        .expect("the node its stub device refused fails");
    assert_eq!(failure.kind, DiagnosticKindOnTheWire::NodeSetupRefused);
    let before = played.what_a_make_anew_alone_keeps();
    played.free_the_failing_device();

    let document = played.the_graph_document_of_the_live_graph();
    played
        .stream
        .reconcile_the_live_graph_to_the_graph_document_from_synchronous_code(
            document,
            LinksAReconcileMakes::EachAsASavedGraphsLink,
        )
        .expect("the reload reconciles");

    played.assert_made_anew_in_place_alone(before, "the failed node the reload kept");
}

/// A node whose stub device is busy, open in another app, as a camera can be, is made anew by
/// the runtime itself once the device is free, with no stop, no edit and no other node set up
/// again; every node keeps its node run id.
///
/// Mental-revert: with `device_busy` taking `restart_the_playback` again the runtime never
/// retries it, and the node stays failed until the stream is stopped and played again.
#[test]
#[serial]
fn a_node_whose_stub_device_was_busy_runs_again_once_the_device_is_free() {
    let played = ThreeNodesOnStubDevices::played(0, Some(StubDevice::Busy));
    let failure = played
        .the_diagnostic_once_answered(A_STREAM_ENDS_WITHIN)
        .expect("the node whose device is busy fails");
    assert_eq!(failure.kind, DiagnosticKindOnTheWire::DeviceBusy);
    assert_eq!(
        failure.recovery,
        DiagnosticRecoveryOnTheWire::WaitWhileTheRuntimeRetries
    );
    let before = played.what_a_make_anew_alone_keeps();

    played.free_the_failing_device();

    played.assert_made_anew_in_place_alone(before, "the node whose device is free again");
}

/// A node failed for a port left without its device stream's format is made anew in place once
/// the link into that port is removed, and the node at the link's other end keeps running with
/// its node run id.
///
/// Mental-revert: without the make-anew of a changed link's ends the reader stays failed, as
/// `device_stream_format_never_settled`, until the stream is stopped and played again.
#[test]
#[serial]
fn a_node_failed_on_a_link_runs_again_once_the_link_is_removed() {
    use crate::core::graph::{InputLinkPortRef, OutputLinkPortRef};
    use crate::core::test_support::{MockChannelsSourceNode, MockDeviceMatchedAudioConsumerNode};

    crate::core::test_support::ensure_test_mocks_registered();
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let stream = an_empty_stream_loaded_into(&runner, project_directory.path(), "unsettled");
    let source = stream
        .add_node(NodeSpec::new(
            MockChannelsSourceNode::node_class_import_path(),
            Value::Null,
        ))
        .expect("the source is added");
    let reader = stream
        .add_node(NodeSpec::new(
            MockDeviceMatchedAudioConsumerNode::node_class_import_path(),
            Value::Null,
        ))
        .expect("the reader is added");
    let link = stream
        .connect(
            OutputLinkPortRef::new(source.as_str(), "audio"),
            InputLinkPortRef::new(reader.as_str(), "audio"),
        )
        .expect("the link is queued");
    stream
        .start()
        .expect("a stream starts whatever its nodes do");
    let deadline = Instant::now() + A_STREAM_ENDS_WITHIN;
    let failure = loop {
        if let Some(diagnostic) = stream.diagnostics_of_its_nodes().into_iter().next() {
            break Some(diagnostic);
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let node_run_ids_before: Vec<NodeRunId> = stream.compiler.scope_reading(|graph| {
        graph
            .traversal()
            .v(())
            .iter()
            .map(|node| node.id.clone())
            .collect()
    });

    stream.disconnect(&link).expect("the link is removed");

    let deadline = Instant::now() + RUNS_AGAIN_WITHIN;
    let runs_again = loop {
        if stream.diagnostics_of_its_nodes().is_empty()
            && stream
                .wait_until_every_node_is_running(Duration::from_millis(10))
                .is_ok()
        {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let node_run_ids_after: Vec<NodeRunId> = stream.compiler.scope_reading(|graph| {
        graph
            .traversal()
            .v(())
            .iter()
            .map(|node| node.id.clone())
            .collect()
    });
    runner.shut_down().expect("the engine shuts down");

    let failure = failure.expect("the reader left without its device stream's format fails");
    assert_eq!(
        failure.kind,
        DiagnosticKindOnTheWire::DeviceStreamFormatNeverSettled
    );
    assert_eq!(failure.recovery, DiagnosticRecoveryOnTheWire::ChangeAnInput);
    assert!(
        runs_again,
        "the reader never ran again once its link was removed"
    );
    assert_eq!(node_run_ids_after, node_run_ids_before);
}
