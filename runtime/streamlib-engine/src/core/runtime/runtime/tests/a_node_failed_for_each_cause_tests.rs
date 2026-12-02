// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node of a playing stream failed for each cause a test can make it fail for, each read as
//! the kind of its own the stream's diagnostics answer.

use std::sync::Once;

use serde_json::{Map, Value};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticKindOnTheWire, DiagnosticOnTheWire,
};

use super::*;
use crate::core::context::{
    RuntimeContextFullAccess, RuntimeContextLimitedAccess, StreamClockSpec,
};
use crate::core::descriptors::{NodeClassImportPath, NodeClassShortName, NodeDescriptor};
use crate::core::error::PrivacyGatedCaptureDevice;
use crate::core::execution::{ExecutionConfig, ProcessExecution};
use crate::core::graph::GraphNode;
use crate::core::nodes::{DynGeneratedNode, NODE_REGISTRY, NodeSpec};

/// How a [`NodeFailingAsItsTypeSays`] fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HowTheNodeFails {
    /// Its setup returns an error.
    ItsSetupIsRefused,
    /// Its setup needs a camera whose access was never asked for.
    ItsSetupNeedsACameraNeverAskedFor,
    /// Its `start()` returns an error.
    ItsStartFails,
    /// Its `start()` panics.
    ItsStartPanics,
    /// Nothing fails it: it runs its own callbacks, which a stepped clock refuses.
    Never,
}

impl HowTheNodeFails {
    const EVERY: [Self; 5] = [
        Self::ItsSetupIsRefused,
        Self::ItsSetupNeedsACameraNeverAskedFor,
        Self::ItsStartFails,
        Self::ItsStartPanics,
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
            _ => Ok(()),
        }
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
                        }))
                    }),
                )
                .expect("register a failing node type");
        }
    });
}

/// The diagnostic `stream`'s one node answers once it failed, or `None` when it did not fail
/// within the wait.
fn the_failure_of_the_one_node_of(
    stream: &LoadedStreamInThisRuntime,
) -> Option<DiagnosticOnTheWire> {
    let deadline = Instant::now() + A_STREAM_ENDS_WITHIN;
    loop {
        if let Some(failure) = stream.diagnostics_of_its_nodes().into_iter().next() {
            return Some(failure);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A node that fails as `how_it_fails` in a playing stream holding it alone, whose clock is
/// `stream_clock`, and the diagnostic its failure is answered as.
fn the_failure_of_a_node_that(
    how_it_fails: HowTheNodeFails,
    stream_clock: StreamClockSpec,
) -> DiagnosticOnTheWire {
    register_the_failing_node_types_once();
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let stream = an_empty_stream_loaded_into(&runner, project_directory.path(), "failing");
    stream
        .compiler
        .scope(|graph, _tx| graph.set_stream_clock_spec(stream_clock));
    stream
        .add_node(NodeSpec::new(how_it_fails.node_type(), Value::Null))
        .expect("the node is added");
    stream
        .start()
        .expect("a stream starts whatever its nodes do");
    let failure = the_failure_of_the_one_node_of(&stream)
        .unwrap_or_else(|| panic!("the node that fails as {how_it_fails:?} never failed"));
    runner.shut_down().expect("the engine shuts down");
    failure
}

/// Each cause a node of a playing stream fails for reads as its own kind, in the runtime's
/// words, while the stream plays on.
///
/// Mental-revert: a node failure that kept one kind for every cause answers each as
/// `node_failed`.
#[test]
#[serial]
fn each_cause_that_fails_a_node_of_a_playing_stream_reads_as_its_own_kind() {
    let cases = [
        (
            HowTheNodeFails::ItsSetupIsRefused,
            StreamClockSpec::Real,
            DiagnosticKindOnTheWire::NodeSetupRefused,
            "no camera at /dev/video9",
        ),
        (
            HowTheNodeFails::ItsSetupNeedsACameraNeverAskedFor,
            StreamClockSpec::Real,
            DiagnosticKindOnTheWire::CaptureDeviceAccessNeverAskedFor,
            "Camera access has not been asked for yet",
        ),
        (
            HowTheNodeFails::ItsStartFails,
            StreamClockSpec::Real,
            DiagnosticKindOnTheWire::NodeStartFailed,
            "the device went away",
        ),
        (
            HowTheNodeFails::ItsStartPanics,
            StreamClockSpec::Real,
            DiagnosticKindOnTheWire::NodePanicked,
            "a callback thread was never made",
        ),
        (
            HowTheNodeFails::Never,
            StreamClockSpec::Stepped {
                step_ns: 1_000_000,
                pace: None,
                stop_after_steps: None,
            },
            DiagnosticKindOnTheWire::NodePacesItselfInASteppedClock,
            "paces itself",
        ),
    ];
    for (how_it_fails, stream_clock, kind, words) in cases {
        let failure = the_failure_of_a_node_that(how_it_fails, stream_clock);
        assert_eq!(failure.kind, kind, "{how_it_fails:?}: {failure:?}");
        assert!(
            failure.words.contains(words),
            "{how_it_fails:?}: {failure:?}"
        );
    }
}
