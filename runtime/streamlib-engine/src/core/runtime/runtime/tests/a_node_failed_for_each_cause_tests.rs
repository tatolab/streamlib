// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node of a playing project failed for each cause a test can make it fail for, each read as
//! the kind of its own the project's diagnostics answer.

use std::sync::Once;

use serde_json::{Map, Value};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticKindOnTheWire, DiagnosticOnTheWire, DiagnosticPlaceOnTheWire,
};

use super::*;
use crate::core::context::{
    ProjectClockSpec, RuntimeContextFullAccess, RuntimeContextLimitedAccess,
};
use crate::core::descriptors::{NodeClassImportPath, NodeClassShortName, NodeDescriptor};
use crate::core::error::{DeviceRefusal, PrivacyGatedCaptureDevice, WhyTheDeviceRefused};
use crate::core::execution::{ExecutionConfig, ProcessExecution};
use crate::core::graph::{
    GraphNode, GraphNodeWithComponents, NodeFailure, NodeFailureCause, ObservableNodeState,
    StateComponent,
};
use crate::core::nodes::{DynGeneratedNode, NODE_REGISTRY, NodeSpec};

/// How a [`NodeFailingAsItsTypeSays`] fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HowTheNodeFails {
    /// Its setup returns an error.
    ItsSetupIsRefused,
    /// Its setup needs a camera whose access was never asked for.
    ItsSetupNeedsACameraNeverAskedFor,
    /// Its setup is refused by its camera, which is not attached.
    ItsCameraIsMissing,
    /// Its setup is refused by its camera, which another holder has open.
    ItsCameraIsBusy,
    /// Its setup is refused by its camera, which it is not permitted to open.
    ItsCameraIsNotPermitted,
    /// Its setup cannot look up its camera, the system having failed a read of its device list.
    ItsDeviceListIsNotRead,
    /// Its `start()` returns an error.
    ItsStartFails,
    /// Its `start()` panics.
    ItsStartPanics,
    /// It says it failed once it started.
    ItSaysItFailed,
    /// It reads as failed unrecoverably, as one whose helper process stopped answering does.
    ItStopsAnswering,
    /// It says it failed only once it is torn down, as a node whose last batch of GPU work its
    /// teardown finds failed does.
    ItsTeardownFindsItFailed,
    /// Nothing fails it: it runs its own callbacks, which a stepped clock refuses.
    Never,
}

impl HowTheNodeFails {
    const EVERY: [Self; 12] = [
        Self::ItsSetupIsRefused,
        Self::ItsSetupNeedsACameraNeverAskedFor,
        Self::ItsCameraIsMissing,
        Self::ItsCameraIsBusy,
        Self::ItsCameraIsNotPermitted,
        Self::ItsDeviceListIsNotRead,
        Self::ItsStartFails,
        Self::ItsStartPanics,
        Self::ItSaysItFailed,
        Self::ItStopsAnswering,
        Self::ItsTeardownFindsItFailed,
        Self::Never,
    ];

    fn node_type(self) -> NodeClassImportPath {
        NodeClassImportPath::new(format!("{}::NodeFailing{self:?}", module_path!()))
            .expect("a module path and a type name make an import path")
    }
}

/// A node that runs its own callbacks and fails as its type says.
struct NodeFailingAsItsTypeSays {
    how_it_fails: HowTheNodeFails,
    descriptor: NodeDescriptor,
    torn_down: bool,
}

impl DynGeneratedNode for NodeFailingAsItsTypeSays {
    fn __generated_setup(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        match self.how_it_fails {
            HowTheNodeFails::ItsSetupIsRefused => {
                Err(Error::Configuration("no camera at /dev/video9".to_owned()))
            }
            HowTheNodeFails::ItsSetupNeedsACameraNeverAskedFor => {
                Err(Error::CaptureDeviceAccessNeverAskedFor {
                    device: PrivacyGatedCaptureDevice::Camera,
                    refusal: "Camera access has not been asked for yet".to_owned(),
                })
            }
            HowTheNodeFails::ItsCameraIsMissing => Err(Error::DeviceRefused(DeviceRefusal {
                why: WhyTheDeviceRefused::Missing,
                words: "no camera at /dev/video9".to_owned(),
            })),
            HowTheNodeFails::ItsCameraIsBusy => Err(Error::DeviceRefused(DeviceRefusal {
                why: WhyTheDeviceRefused::Busy,
                words: "/dev/video9 is busy".to_owned(),
            })),
            HowTheNodeFails::ItsCameraIsNotPermitted => Err(Error::DeviceRefused(DeviceRefusal {
                why: WhyTheDeviceRefused::NotPermitted,
                words: "/dev/video9 is not permitted".to_owned(),
            })),
            HowTheNodeFails::ItsDeviceListIsNotRead => Err(Error::DeviceRefused(DeviceRefusal {
                why: WhyTheDeviceRefused::ListNotRead,
                words: "the system could not list its video devices".to_owned(),
            })),
            _ => Ok(()),
        }
    }

    fn __generated_teardown(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        self.torn_down = true;
        Ok(())
    }

    fn process(&mut self, _ctx: &RuntimeContextLimitedAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn start(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        match self.how_it_fails {
            HowTheNodeFails::ItsStartFails => {
                Err(Error::Configuration("the device went away".to_owned()))
            }
            HowTheNodeFails::ItsStartPanics => panic!("a callback thread was never made"),
            _ => Ok(()),
        }
    }

    fn stop(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn name(&self) -> &str {
        "NodeFailingAsItsTypeSays"
    }

    fn descriptor(&self) -> Option<NodeDescriptor> {
        Some(self.descriptor.clone())
    }

    fn failure_the_node_reported_of_itself(&self) -> Option<NodeFailure> {
        let words = match self.how_it_fails {
            HowTheNodeFails::ItSaysItFailed => "its encoder ran out of buffers",
            HowTheNodeFails::ItsTeardownFindsItFailed if self.torn_down => {
                "its last batch of GPU work did not complete"
            }
            _ => return None,
        };
        Some(NodeFailure {
            cause: NodeFailureCause::FailedItself,
            words: words.to_owned(),
        })
    }

    fn has_failed_unrecoverably(&self) -> bool {
        self.how_it_fails == HowTheNodeFails::ItStopsAnswering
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

    fn set_unlinked_input_values(&mut self, _input_values: &Map<String, Value>) -> Result<()> {
        Ok(())
    }

    fn to_runtime_json(&self) -> Value {
        Value::Null
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Register a node type for each way [`NodeFailingAsItsTypeSays`] fails, once per process.
fn register_the_failing_node_types_once() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        for how_it_fails in HowTheNodeFails::EVERY {
            let descriptor = NodeDescriptor::new(
                NodeClassShortName::new(format!("NodeFailing{how_it_fails:?}"))
                    .expect("a type name is a short name"),
                how_it_fails.node_type(),
                "a node that fails as its type says",
            );
            let described = descriptor.clone();
            NODE_REGISTRY
                .register_with_a_constructor_for_a_test(
                    descriptor,
                    Box::new(move |_node: &GraphNode| {
                        Ok(Box::new(NodeFailingAsItsTypeSays {
                            how_it_fails,
                            descriptor: described.clone(),
                            torn_down: false,
                        }))
                    }),
                )
                .expect("register a failing node type");
        }
    });
}

/// The state of `project`'s first node, held from before the start: a project whose clock steps
/// stops itself as its node fails, removing the node, and its failure is read from it then.
fn the_state_of_the_first_node_of(
    project: &LoadedProjectInThisRuntime,
) -> Option<Arc<ObservableNodeState>> {
    project.compiler.scope_reading(|graph| {
        graph
            .traversal()
            .v(())
            .first()
            .and_then(|node| node.get::<StateComponent>())
            .map(StateComponent::clone_inner)
    })
}

/// The diagnostic `project`'s one node answers once it failed, or `None` when it did not fail
/// within the wait; once the node is gone, the failure `state_of_the_node` holds.
fn the_failure_of_the_one_node_of(
    project: &LoadedProjectInThisRuntime,
    state_of_the_node: Option<Arc<ObservableNodeState>>,
) -> Option<DiagnosticOnTheWire> {
    let deadline = Instant::now() + A_PROJECT_ENDS_WITHIN;
    loop {
        if let Some(failure) = project.diagnostics_of_its_nodes().into_iter().next() {
            return Some(failure);
        }
        if let Some(failure) = state_of_the_node.as_ref().and_then(|state| state.failure()) {
            return Some(DiagnosticOnTheWire::of(
                failure.cause.on_the_wire(),
                DiagnosticPlaceOnTheWire::Project,
                failure.words,
            ));
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A node that fails as `how_it_fails` in a playing project holding it alone, whose clock is
/// `project_clock`, and the diagnostic its failure is answered as.
fn the_failure_of_a_node_that(
    how_it_fails: HowTheNodeFails,
    project_clock: ProjectClockSpec,
) -> DiagnosticOnTheWire {
    register_the_failing_node_types_once();
    the_failure_of_the_one_node_of_type(how_it_fails.node_type(), project_clock)
        .unwrap_or_else(|| panic!("the node that fails as {how_it_fails:?} never failed"))
}

/// A node of `node_type` in a playing project holding it alone, whose clock is `project_clock`,
/// and the diagnostic its failure is answered as, or `None` when it did not fail.
fn the_failure_of_the_one_node_of_type(
    node_type: NodeClassImportPath,
    project_clock: ProjectClockSpec,
) -> Option<DiagnosticOnTheWire> {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "failing");
    project
        .compiler
        .scope(|graph, _tx| graph.set_project_clock_spec(project_clock));
    project
        .add_node(NodeSpec::new(node_type, Value::Null))
        .expect("the node is added");
    let state_of_the_node = the_state_of_the_first_node_of(&project);
    project
        .start()
        .expect("a project starts whatever its nodes do");
    let failure = the_failure_of_the_one_node_of(&project, state_of_the_node);
    runner.shut_down().expect("the engine shuts down");
    failure
}

/// Each cause a node of a playing project fails for reads as its own kind, in the runtime's
/// words, while the project plays on.
///
/// Mental-revert: a node failure that kept one kind for every cause answers each as
/// `node_failed`.
#[test]
#[serial]
fn each_cause_that_fails_a_node_of_a_playing_project_reads_as_its_own_kind() {
    let cases = [
        (
            HowTheNodeFails::ItsSetupIsRefused,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::NodeSetupRefused,
            "no camera at /dev/video9",
        ),
        (
            HowTheNodeFails::ItsSetupNeedsACameraNeverAskedFor,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::CaptureDeviceAccessNeverAskedFor,
            "Camera access has not been asked for yet",
        ),
        (
            HowTheNodeFails::ItsCameraIsMissing,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::DeviceMissing,
            "no camera at /dev/video9",
        ),
        (
            HowTheNodeFails::ItsCameraIsBusy,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::DeviceBusy,
            "/dev/video9 is busy",
        ),
        (
            HowTheNodeFails::ItsCameraIsNotPermitted,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::DeviceNotPermitted,
            "/dev/video9 is not permitted",
        ),
        (
            HowTheNodeFails::ItsDeviceListIsNotRead,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::DeviceListNotRead,
            "the system could not list its video devices",
        ),
        (
            HowTheNodeFails::ItsStartFails,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::NodeStartFailed,
            "the device went away",
        ),
        (
            HowTheNodeFails::ItsStartPanics,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::NodePanicked,
            "a callback thread was never made",
        ),
        (
            HowTheNodeFails::ItSaysItFailed,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::NodeFailedItself,
            "its encoder ran out of buffers",
        ),
        (
            HowTheNodeFails::ItStopsAnswering,
            ProjectClockSpec::real(),
            DiagnosticKindOnTheWire::HelperProcessStoppedAnswering,
            "stopped answering",
        ),
        (
            HowTheNodeFails::Never,
            ProjectClockSpec::Stepped {
                step_ns: 1_000_000,
                pace: None,
                stop_after_steps: None,
            },
            DiagnosticKindOnTheWire::NodePacesItselfInASteppedClock,
            "paces itself",
        ),
    ];
    for (how_it_fails, project_clock, kind, words) in cases {
        let failure = the_failure_of_a_node_that(how_it_fails, project_clock);
        assert_eq!(failure.kind, kind, "{how_it_fails:?}: {failure:?}");
        assert!(
            failure.words.contains(words),
            "{how_it_fails:?}: {failure:?}"
        );
    }
}

/// A node whose input port takes its format from its device's project, which nothing settled
/// by its body or its first builds, fails as `device_stream_format_never_settled`.
///
/// Mental-revert: a node failure that kept one kind for every cause answers it as
/// `node_failed`.
#[test]
#[serial]
fn a_node_whose_device_stream_format_never_settled_reads_as_its_own_kind() {
    use crate::core::graph::{InputLinkPortRef, OutputLinkPortRef};
    use crate::core::test_support::{MockChannelsSourceNode, MockDeviceMatchedAudioConsumerNode};

    crate::core::test_support::ensure_test_mocks_registered();
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "unsettled");
    let source = project
        .add_node(NodeSpec::new(
            MockChannelsSourceNode::node_class_import_path(),
            Value::Null,
        ))
        .expect("the source is added");
    let reader = project
        .add_node(NodeSpec::new(
            MockDeviceMatchedAudioConsumerNode::node_class_import_path(),
            Value::Null,
        ))
        .expect("the reader is added");
    project
        .connect(
            OutputLinkPortRef::new(source.as_str(), "audio"),
            InputLinkPortRef::new(reader.as_str(), "audio"),
        )
        .expect("the link is queued");
    project
        .start()
        .expect("a project starts whatever its nodes do");
    let failure = the_failure_of_the_one_node_of(&project, None);
    runner.shut_down().expect("the engine shuts down");
    let failure = failure.expect("a node left awaiting its device's project format fails");

    assert_eq!(
        failure.kind,
        DiagnosticKindOnTheWire::DeviceStreamFormatNeverSettled,
        "{failure:?}"
    );
    assert!(failure.words.contains("match_device"), "{failure:?}");
}

/// A node refused at its setup, and a node that fails once it runs, each leave their project
/// listed running, loaded and degraded, with the node's failure as its diagnostic at that node:
/// what `tatolab projects` and Studio read to show the project degraded.
///
/// Mental-revert: listing a project whose node failed as healthy, or as failed, answers neither
/// `degraded` nor the node's diagnostic.
#[test]
#[serial]
fn a_node_refused_at_setup_or_failed_once_it_runs_lists_its_project_running_and_degraded() {
    use streamlib_runtime_client_contract::local_api_wire_contract::{
        ProjectHealthOnTheWire, ProjectLoadOnTheWire,
    };

    use crate::core::runtime::OpenProjectListingState;

    register_the_failing_node_types_once();
    for (how_it_fails, kind) in [
        (
            HowTheNodeFails::ItsSetupIsRefused,
            DiagnosticKindOnTheWire::NodeSetupRefused,
        ),
        (
            HowTheNodeFails::ItSaysItFailed,
            DiagnosticKindOnTheWire::NodeFailedItself,
        ),
    ] {
        let project_directory = a_project_directory_this_test_owns();
        let runner = Runner::new().expect("Runner::new");
        let project = an_empty_project_loaded_into(&runner, project_directory.path(), "failing");
        project
            .add_node(NodeSpec::new(how_it_fails.node_type(), Value::Null))
            .expect("the node is added");
        let state_of_the_node = the_state_of_the_first_node_of(&project);
        project
            .start()
            .expect("a project starts whatever its nodes do");
        the_failure_of_the_one_node_of(&project, state_of_the_node)
            .unwrap_or_else(|| panic!("the node that fails as {how_it_fails:?} never failed"));

        let listed = runner
            .list_open_projects()
            .into_iter()
            .find(|listed| listed.project_id == project.project_id())
            .expect("the project is listed");
        runner.shut_down().expect("the engine shuts down");

        assert_eq!(
            listed.state,
            OpenProjectListingState::Running,
            "{how_it_fails:?}"
        );
        assert_eq!(listed.failed_because, None, "{how_it_fails:?}");
        assert_eq!(
            listed.condition.load,
            ProjectLoadOnTheWire::Loaded,
            "{how_it_fails:?}"
        );
        assert_eq!(
            listed.condition.health,
            ProjectHealthOnTheWire::Degraded,
            "{how_it_fails:?}"
        );
        assert!(
            listed
                .condition
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.kind == kind
                    && matches!(&diagnostic.place, DiagnosticPlaceOnTheWire::Node { .. })),
            "{how_it_fails:?}: {:?}",
            listed.condition.diagnostics
        );
    }
}

/// A node whose teardown is where its failure is found, as one whose last batch of GPU work its
/// teardown finds failed, ends failed in its own words rather than stopped, once its project
/// stops.
#[test]
#[serial]
fn a_node_whose_teardown_finds_it_failed_ends_failed_rather_than_stopped() {
    register_the_failing_node_types_once();
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "failing");
    project
        .add_node(NodeSpec::new(
            HowTheNodeFails::ItsTeardownFindsItFailed.node_type(),
            Value::Null,
        ))
        .expect("the node is added");
    let state_of_the_node = the_state_of_the_first_node_of(&project).expect("the node has a state");
    project
        .start()
        .expect("a project starts whatever its nodes do");
    assert_eq!(
        state_of_the_node.failure(),
        None,
        "it fails only at its teardown"
    );
    project.stop().expect("the project stops");
    runner.shut_down().expect("the engine shuts down");

    let failure = state_of_the_node
        .failure()
        .expect("the failure its teardown found ends the node failed");
    assert_eq!(failure.words, "its last batch of GPU work did not complete");
}
