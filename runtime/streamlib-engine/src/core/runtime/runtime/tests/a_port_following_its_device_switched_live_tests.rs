// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node whose audio input port takes its window from the device its computed value opens: the
//! port windows by the device opened first, though the node's body opened none, and by the device
//! switched to, of another rate and channel count, while its project runs, as it would had the
//! project opened on it. A node whose computed value lands without settling the port fails.

use std::sync::Once;

use serde_json::{Value, json};

use super::*;
use crate::core::context::{AudioSampleFormat, AudioStreamFormat, RuntimeContextLimitedAccess};
use crate::core::graph::{
    InputLinkPortRef, NodeRunId, ObservableNodeState, OutputLinkPortRef, StateComponent,
};
use crate::core::nodes::NodeState;
use crate::core::nodes::{NODE_REGISTRY, NodeSpec};
use crate::core::runtime::projects_loaded_in_this_runtime::loaded_project::InputValueSetOnANode;
use crate::iceoryx2::{AudioWindowContractMatchingADeviceStream, InputMailboxes};
use crate::sdk::nodes::{Input, computed};

/// How long the stub device takes to open, so the build opening it lands well after the node's
/// body returned.
const THE_STUB_DEVICE_OPENS_IN: Duration = Duration::from_millis(50);

const fn a_stub_device_format(sample_rate: u32, channels: u32) -> AudioStreamFormat {
    AudioStreamFormat {
        sample_rate,
        channels,
        sample_format: AudioSampleFormat::F32,
    }
}

/// Open the stub device, which opens in whatever format it is asked for after
/// [`THE_STUB_DEVICE_OPENS_IN`], and settle the node's `audio` port from `opened_at`, its window
/// ten milliseconds of it.
fn open_the_stub_device_and_settle_the_port_from_it(
    inputs: &InputMailboxes,
    opened_at: AudioStreamFormat,
) -> Result<AudioStreamFormat> {
    std::thread::sleep(THE_STUB_DEVICE_OPENS_IN);
    inputs.settle_a_ports_device_matched_audio_window_contract(
        "audio",
        &AudioWindowContractMatchingADeviceStream {
            device_stream_format: opened_at,
            window_size_in_per_channel_samples: opened_at.sample_rate / 100,
            hop_in_per_channel_samples: opened_at.sample_rate / 100,
        },
    )?;
    Ok(opened_at)
}

/// A node whose `audio` port windows by its stub device: its one computed value opens the device
/// its inputs name, first and whenever they change; its body opens none.
#[crate::sdk::node(
    execution = reactive,
    input("audio", delivery_profile = "ordered", audio_window = match_device, pin_type = Audio),
    input("device_sample_rate", description = "The rate its stub device opens at.", value = u32, default = 48_000),
    input("device_channels", description = "The channel count its stub device opens at.", value = u32, default = 2),
)]
fn a_node_following_its_stub_device(
    device_sample_rate: Input<u32>,
    device_channels: Input<u32>,
    inputs: InputMailboxes,
) -> Result<impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()>> {
    let device = {
        let inputs = inputs.clone();
        computed(move |_ctx| {
            open_the_stub_device_and_settle_the_port_from_it(
                &inputs,
                a_stub_device_format(*device_sample_rate.get(), *device_channels.get()),
            )
        })
    };
    Ok(move |_ctx: &RuntimeContextLimitedAccess<'_>| {
        let _ = device.get();
        while inputs.read_raw("audio")?.is_some() {}
        Ok(())
    })
}

fn the_node_following_its_stub_device() -> crate::core::descriptors::NodeClassImportPath {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ANodeFollowingItsStubDevice::Node>());
    ANodeFollowingItsStubDevice::Node::node_class_import_path()
}

/// The `audio_window` the graph renders on `node`'s `audio` port.
fn the_window_rendered_on_the_audio_port_of(
    project: &LoadedProjectInThisRuntime,
    node: &NodeRunId,
) -> Value {
    project.compiler.scope(|graph, _tx| {
        let rendered = serde_json::to_value(crate::core::json_schema::GraphNodeOutput::from(
            graph
                .traversal()
                .v(node)
                .first()
                .expect("the node is in the graph"),
        ))
        .expect("a node renders");
        rendered["ports"]["inputs"]
            .as_array()
            .and_then(|inputs| inputs.iter().find(|port| port["name"] == "audio"))
            .map(|port| port["audio_window"].clone())
            .unwrap_or(Value::Null)
    })
}

fn a_device_window(sample_rate: u32, channels: u32) -> Value {
    json!({
        "resolved_from": "device",
        "sample_rate": sample_rate,
        "channels": channels,
        "dtype": "f32",
        "window_size": sample_rate / 100,
        "hop": sample_rate / 100,
    })
}

/// What `project` renders on `node`'s `audio` port once it is `expected`, or when the wait ends.
fn the_window_once_it_is(
    project: &LoadedProjectInThisRuntime,
    node: &NodeRunId,
    expected: &Value,
) -> Value {
    let deadline = Instant::now() + A_PROJECT_ENDS_WITHIN;
    loop {
        let rendered = the_window_rendered_on_the_audio_port_of(project, node);
        if rendered == *expected || Instant::now() >= deadline {
            return rendered;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Mental-revert: a port settled once refuses the computed value's settle from the device
/// switched to, so the build fails and the port keeps the 48 kHz stereo window of 480; and a
/// port checked as the node's body returns, before the build opening its device lands, fails
/// the node as `device_stream_format_never_settled` and no node runs.
#[test]
#[serial]
fn a_device_switched_live_to_another_format_settles_the_ports_window_again() {
    use crate::core::test_support::MockChannelsSourceNode;

    crate::core::test_support::ensure_test_mocks_registered();
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project =
        an_empty_project_loaded_into(&runner, project_directory.path(), "device-switched-live");
    let source = project
        .add_node(NodeSpec::new(
            MockChannelsSourceNode::node_class_import_path(),
            Value::Null,
        ))
        .expect("the source is added");
    let follower = project
        .add_node(NodeSpec::new(
            the_node_following_its_stub_device(),
            Value::Null,
        ))
        .expect("the node following its device is added");
    project
        .connect(
            OutputLinkPortRef::new(source.as_str(), "audio"),
            InputLinkPortRef::new(follower.as_str(), "audio"),
        )
        .expect("the link is queued");
    project.start().expect("the project starts");
    project
        .wait_until_every_node_is_running(Duration::from_secs(30))
        .expect("every node runs");
    let on_the_default_device =
        the_window_once_it_is(&project, &follower, &a_device_window(48_000, 2));

    project
        .set_the_input_values_of_a_node(
            &follower,
            vec![
                InputValueSetOnANode {
                    input: "device_sample_rate".to_owned(),
                    member: None,
                    value: Some(json!(44_100)),
                },
                InputValueSetOnANode {
                    input: "device_channels".to_owned(),
                    member: None,
                    value: Some(json!(1)),
                },
            ],
        )
        .expect("the device is switched while the project runs");
    let on_the_device_switched_to =
        the_window_once_it_is(&project, &follower, &a_device_window(44_100, 1));
    let still_running = project.wait_until_every_node_is_running(Duration::from_secs(1));
    let diagnostics = project.diagnostics_of_its_nodes();
    runner.shut_down().expect("the engine shuts down");

    assert_eq!(on_the_default_device, a_device_window(48_000, 2));
    assert_eq!(
        on_the_device_switched_to,
        a_device_window(44_100, 1),
        "the port windows by the device switched to"
    );
    still_running.expect("the switch fails nothing");
    assert!(diagnostics.is_empty(), "nothing failed: {diagnostics:?}");
}

/// A node whose `audio` port takes its window from its device, whose one computed value opens the
/// stub device without settling the port.
#[crate::sdk::node(
    execution = reactive,
    input("audio", delivery_profile = "ordered", audio_window = match_device, pin_type = Audio),
)]
fn a_node_opening_its_stub_device_without_settling_its_port(
    inputs: InputMailboxes,
) -> Result<impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()>> {
    let device = computed(move |_ctx| {
        std::thread::sleep(THE_STUB_DEVICE_OPENS_IN);
        Ok::<_, crate::core::error::Error>(a_stub_device_format(48_000, 2))
    });
    Ok(move |_ctx: &RuntimeContextLimitedAccess<'_>| {
        let _ = device.get();
        while inputs.read_raw("audio")?.is_some() {}
        Ok(())
    })
}

fn the_node_opening_its_stub_device_without_settling_its_port()
-> crate::core::descriptors::NodeClassImportPath {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<ANodeOpeningItsStubDeviceWithoutSettlingItsPort::Node>()
    });
    ANodeOpeningItsStubDeviceWithoutSettlingItsPort::Node::node_class_import_path()
}

/// Mental-revert: a node let run once its body returned, whatever its first builds settle, never
/// fails, and its port hands it nothing for as long as it runs.
#[test]
#[serial]
fn a_node_whose_first_build_lands_without_settling_its_port_fails_as_never_settled() {
    use crate::core::test_support::MockChannelsSourceNode;
    use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

    crate::core::test_support::ensure_test_mocks_registered();
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project =
        an_empty_project_loaded_into(&runner, project_directory.path(), "first-build-unsettled");
    let source = project
        .add_node(NodeSpec::new(
            MockChannelsSourceNode::node_class_import_path(),
            Value::Null,
        ))
        .expect("the source is added");
    let reader = project
        .add_node(NodeSpec::new(
            the_node_opening_its_stub_device_without_settling_its_port(),
            Value::Null,
        ))
        .expect("the node opening its device is added");
    project
        .connect(
            OutputLinkPortRef::new(source.as_str(), "audio"),
            InputLinkPortRef::new(reader.as_str(), "audio"),
        )
        .expect("the link is queued");
    project.start().expect("the project starts");
    let deadline = Instant::now() + A_PROJECT_ENDS_WITHIN;
    // The node shows its computed value building its first value until that build lands.
    let failure = loop {
        let diagnostics = project.diagnostics_of_its_nodes();
        let still_building = diagnostics
            .iter()
            .all(|diagnostic| diagnostic.kind == DiagnosticKindOnTheWire::ComputedValueNotYetBuilt);
        if !still_building || Instant::now() >= deadline {
            break diagnostics;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    runner.shut_down().expect("the engine shuts down");
    let [failure] = failure
        .try_into()
        .expect("a port its first build left unsettled fails its node, and nothing else");

    assert_eq!(
        failure.kind,
        DiagnosticKindOnTheWire::DeviceStreamFormatNeverSettled,
        "{failure:?}"
    );
    assert!(
        failure.words.contains("match_device") && failure.words.contains("audio"),
        "{failure:?}"
    );
}

/// Whether the slow stub device began opening, whether its test let it open, and whether it
/// opened.
static THE_SLOW_DEVICE_BEGAN_OPENING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static THE_SLOW_DEVICE_MAY_OPEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static THE_SLOW_DEVICE_OPENED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// A node whose `audio` port takes its window from its device, whose one computed value opens a
/// slow stub device, which opens once its test lets it, without settling the port.
#[crate::sdk::node(
    execution = reactive,
    input("audio", delivery_profile = "ordered", audio_window = match_device, pin_type = Audio),
)]
fn a_node_whose_device_opens_slowly(
    inputs: InputMailboxes,
) -> Result<impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()>> {
    use std::sync::atomic::Ordering;

    let device = computed(move |_ctx| {
        THE_SLOW_DEVICE_BEGAN_OPENING.store(true, Ordering::SeqCst);
        while !THE_SLOW_DEVICE_MAY_OPEN.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        THE_SLOW_DEVICE_OPENED.store(true, Ordering::SeqCst);
        Ok::<_, crate::core::error::Error>(a_stub_device_format(48_000, 2))
    });
    Ok(move |_ctx: &RuntimeContextLimitedAccess<'_>| {
        let _ = device.get();
        while inputs.read_raw("audio")?.is_some() {}
        Ok(())
    })
}

/// A node whose `audio` port takes its window from its device, whose one computed value is
/// refused by its device.
#[crate::sdk::node(
    execution = reactive,
    input("audio", delivery_profile = "ordered", audio_window = match_device, pin_type = Audio),
)]
fn a_node_whose_device_fails_to_open(
    inputs: InputMailboxes,
) -> Result<impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()>> {
    let device = computed(move |_ctx| {
        Err::<AudioStreamFormat, _>(crate::core::error::Error::Configuration(
            "the stub device would not open".to_owned(),
        ))
    });
    Ok(move |_ctx: &RuntimeContextLimitedAccess<'_>| {
        let _ = device.get();
        while inputs.read_raw("audio")?.is_some() {}
        Ok(())
    })
}

fn the_node_whose_device_opens_slowly() -> crate::core::descriptors::NodeClassImportPath {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ANodeWhoseDeviceOpensSlowly::Node>());
    ANodeWhoseDeviceOpensSlowly::Node::node_class_import_path()
}

fn the_node_whose_device_fails_to_open() -> crate::core::descriptors::NodeClassImportPath {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ANodeWhoseDeviceFailsToOpen::Node>());
    ANodeWhoseDeviceFailsToOpen::Node::node_class_import_path()
}

/// A project of a source linked to a node of `node_type` reading its `audio`, started, and the
/// node's run id.
fn a_started_project_feeding_a_node_of(
    runner: &Runner,
    project_directory: &std::path::Path,
    node_type: crate::core::descriptors::NodeClassImportPath,
) -> (Arc<LoadedProjectInThisRuntime>, NodeRunId) {
    use crate::core::test_support::MockChannelsSourceNode;

    crate::core::test_support::ensure_test_mocks_registered();
    let project = an_empty_project_loaded_into(runner, project_directory, "device-node");
    let source = project
        .add_node(NodeSpec::new(
            MockChannelsSourceNode::node_class_import_path(),
            Value::Null,
        ))
        .expect("the source is added");
    let reader = project
        .add_node(NodeSpec::new(node_type, Value::Null))
        .expect("the device node is added");
    project
        .connect(
            OutputLinkPortRef::new(source.as_str(), "audio"),
            InputLinkPortRef::new(reader.as_str(), "audio"),
        )
        .expect("the link is queued");
    project.start().expect("the project starts");
    (project, reader)
}

fn the_state_of(
    project: &LoadedProjectInThisRuntime,
    node: &NodeRunId,
) -> Arc<ObservableNodeState> {
    use crate::core::graph::GraphNodeWithComponents;

    project.compiler.scope_reading(|graph| {
        graph
            .traversal()
            .v(node)
            .first()
            .and_then(|node| node.get::<StateComponent>())
            .map(StateComponent::clone_inner)
            .expect("the node holds its state")
    })
}

/// Mental-revert: a wait for the first builds that never looks at the shutdown keeps waiting for
/// the slow device after the engine shut down, then refuses the port as
/// `device_stream_format_never_settled` on a node no longer in any project.
#[test]
#[serial]
fn a_node_shut_down_while_its_first_build_opens_its_device_stops_unrefused() {
    use std::sync::atomic::Ordering;

    THE_SLOW_DEVICE_BEGAN_OPENING.store(false, Ordering::SeqCst);
    THE_SLOW_DEVICE_MAY_OPEN.store(false, Ordering::SeqCst);
    THE_SLOW_DEVICE_OPENED.store(false, Ordering::SeqCst);
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let (project, reader) = a_started_project_feeding_a_node_of(
        &runner,
        project_directory.path(),
        the_node_whose_device_opens_slowly(),
    );
    let state = the_state_of(&project, &reader);
    let wait_until = |done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + A_PROJECT_ENDS_WITHIN;
        while !done() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        done()
    };
    let began_opening = wait_until(&|| THE_SLOW_DEVICE_BEGAN_OPENING.load(Ordering::SeqCst));
    let (stopping_while_it_opened, shut_down) = std::thread::scope(|scope| {
        // The engine's shutdown waits out the build in flight, so it runs beside the test, which
        // lets the device open only once the node is stopping.
        let shutting_down = scope.spawn(|| runner.shut_down());
        let stopping = wait_until(&|| state.current() == NodeState::Stopping);
        // The shutdown is sent just after the node is marked stopping.
        std::thread::sleep(Duration::from_millis(50));
        let stopping_while_it_opened = stopping && !THE_SLOW_DEVICE_OPENED.load(Ordering::SeqCst);
        THE_SLOW_DEVICE_MAY_OPEN.store(true, Ordering::SeqCst);
        (
            stopping_while_it_opened,
            shutting_down.join().expect("the shutdown does not panic"),
        )
    });
    shut_down.expect("the engine shuts down");

    assert!(
        began_opening,
        "the node's first build began opening its device"
    );
    assert!(
        stopping_while_it_opened,
        "the engine must stop the node while its device opens, or the test proves nothing"
    );
    assert_eq!(
        state.failure(),
        None,
        "a node shut down while it waits is not refused"
    );
    assert_ne!(state.current(), NodeState::Running);
}

/// Mental-revert: a wait that refuses the port whenever its first builds end, failed or landed,
/// shows the node as `device_stream_format_never_settled`, hiding why its device did not open.
#[test]
#[serial]
fn a_node_whose_first_build_fails_to_open_its_device_shows_that_failure() {
    use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let (project, _reader) = a_started_project_feeding_a_node_of(
        &runner,
        project_directory.path(),
        the_node_whose_device_fails_to_open(),
    );
    let deadline = Instant::now() + A_PROJECT_ENDS_WITHIN;
    let diagnostics = loop {
        let diagnostics = project.diagnostics_of_its_nodes();
        let shown = diagnostics
            .iter()
            .any(|diagnostic| diagnostic.kind != DiagnosticKindOnTheWire::ComputedValueNotYetBuilt);
        if shown || Instant::now() >= deadline {
            break diagnostics;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let running = project.wait_until_every_node_is_running(Duration::from_secs(5));
    runner.shut_down().expect("the engine shuts down");

    let [diagnostic] = diagnostics
        .try_into()
        .expect("the build's failure, and nothing else");
    assert_eq!(
        diagnostic.kind,
        DiagnosticKindOnTheWire::ComputedValueBuildFailed,
        "{diagnostic:?}"
    );
    assert!(
        diagnostic.words.contains("the stub device would not open"),
        "{diagnostic:?}"
    );
    running.expect("a node whose build failed runs, and runs again once its device opens");
}

/// The stub device opened at `sample_rate`, in stereo, once its node's input names a rate: at `0`
/// it would not open.
fn the_stub_device_opened_once_a_rate_is_named(
    sample_rate: u32,
    opened: impl FnOnce(AudioStreamFormat) -> Result<AudioStreamFormat>,
) -> Result<AudioStreamFormat> {
    if sample_rate == 0 {
        return Err(crate::core::error::Error::Configuration(
            "the stub device would not open".to_owned(),
        ));
    }
    opened(a_stub_device_format(sample_rate, 2))
}

/// A node whose `audio` port takes its window from its device, whose one computed value fails to
/// open the stub device until its input names a rate, then opens it without settling the port.
#[crate::sdk::node(
    execution = reactive,
    input("audio", delivery_profile = "ordered", audio_window = match_device, pin_type = Audio),
    input("device_sample_rate", description = "The rate its stub device opens at; 0 opens none.", value = u32, default = 0),
)]
fn a_node_opening_its_device_once_asked_without_settling_its_port(
    device_sample_rate: Input<u32>,
    inputs: InputMailboxes,
) -> Result<impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()>> {
    let device = computed(move |_ctx| {
        the_stub_device_opened_once_a_rate_is_named(*device_sample_rate.get(), Ok)
    });
    Ok(move |_ctx: &RuntimeContextLimitedAccess<'_>| {
        let _ = device.get();
        while inputs.read_raw("audio")?.is_some() {}
        Ok(())
    })
}

/// A node whose `audio` port takes its window from its device, whose one computed value fails to
/// open the stub device until its input names a rate, then opens it and settles the port from it.
#[crate::sdk::node(
    execution = reactive,
    input("audio", delivery_profile = "ordered", audio_window = match_device, pin_type = Audio),
    input("device_sample_rate", description = "The rate its stub device opens at; 0 opens none.", value = u32, default = 0),
)]
fn a_node_opening_its_device_once_asked_settling_its_port(
    device_sample_rate: Input<u32>,
    inputs: InputMailboxes,
) -> Result<impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()>> {
    let device = {
        let inputs = inputs.clone();
        computed(move |_ctx| {
            the_stub_device_opened_once_a_rate_is_named(*device_sample_rate.get(), |format| {
                open_the_stub_device_and_settle_the_port_from_it(&inputs, format)
            })
        })
    };
    Ok(move |_ctx: &RuntimeContextLimitedAccess<'_>| {
        let _ = device.get();
        while inputs.read_raw("audio")?.is_some() {}
        Ok(())
    })
}

fn the_node_opening_its_device_once_asked_without_settling_its_port()
-> crate::core::descriptors::NodeClassImportPath {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<ANodeOpeningItsDeviceOnceAskedWithoutSettlingItsPort::Node>()
    });
    ANodeOpeningItsDeviceOnceAskedWithoutSettlingItsPort::Node::node_class_import_path()
}

fn the_node_opening_its_device_once_asked_settling_its_port()
-> crate::core::descriptors::NodeClassImportPath {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<ANodeOpeningItsDeviceOnceAskedSettlingItsPort::Node>()
    });
    ANodeOpeningItsDeviceOnceAskedSettlingItsPort::Node::node_class_import_path()
}

/// The diagnostics of `project`'s nodes once one of them is none of `shown_until`, or when the
/// wait ends.
fn the_diagnostics_once_one_is_not(
    project: &LoadedProjectInThisRuntime,
    shown_until: &[streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire],
) -> Vec<streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticOnTheWire> {
    crate::core::runtime::a_project_of_one_node_for_a_test::once_it_holds(
        || project.diagnostics_of_its_nodes(),
        |diagnostics| {
            diagnostics
                .iter()
                .any(|diagnostic| !shown_until.contains(&diagnostic.kind))
        },
    )
}

/// `project`'s node `node`, whose first build failed and which runs showing that failure, with its
/// device asked to open at 48 kHz.
fn the_device_asked_to_open_after_its_first_build_failed(
    project: &LoadedProjectInThisRuntime,
    node: &NodeRunId,
) {
    use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

    let first_build = the_diagnostics_once_one_is_not(
        project,
        &[DiagnosticKindOnTheWire::ComputedValueNotYetBuilt],
    );
    let [failed] = first_build
        .try_into()
        .expect("the first build's failure, and nothing else");
    assert_eq!(
        failed.kind,
        DiagnosticKindOnTheWire::ComputedValueBuildFailed,
        "{failed:?}"
    );
    project
        .wait_until_every_node_is_running(Duration::from_secs(5))
        .expect("a node whose first build failed runs");
    project
        .set_the_input_values_of_a_node(
            node,
            vec![InputValueSetOnANode {
                input: "device_sample_rate".to_owned(),
                member: None,
                value: Some(json!(48_000)),
            }],
        )
        .expect("the device is asked to open while the project runs");
}

/// Mental-revert: a port checked only while the node sets up is never refused once its first
/// build failed: the build landing after the input changed leaves the node running with no
/// diagnostic, and its port hands it nothing.
#[test]
#[serial]
fn a_node_whose_failed_first_build_lands_without_settling_its_port_fails_as_never_settled() {
    use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let (project, node) = a_started_project_feeding_a_node_of(
        &runner,
        project_directory.path(),
        the_node_opening_its_device_once_asked_without_settling_its_port(),
    );

    the_device_asked_to_open_after_its_first_build_failed(&project, &node);
    // The build failed before shows until the new one runs, which shows building until it lands.
    let after_it_landed = the_diagnostics_once_one_is_not(
        &project,
        &[
            DiagnosticKindOnTheWire::ComputedValueBuildFailed,
            DiagnosticKindOnTheWire::ComputedValueNotYetBuilt,
        ],
    );
    let state = the_state_of(&project, &node);
    runner.shut_down().expect("the engine shuts down");

    let [failure] = after_it_landed
        .try_into()
        .expect("a port the landed build left unsettled fails its node, and nothing else");
    assert_eq!(
        failure.kind,
        DiagnosticKindOnTheWire::DeviceStreamFormatNeverSettled,
        "{failure:?}"
    );
    assert!(
        failure.words.contains("match_device") && failure.words.contains("audio"),
        "{failure:?}"
    );
    assert_eq!(
        state.failure_cause(),
        Some(crate::core::graph::NodeFailureCause::DeviceStreamFormatNeverSettled)
    );
}

/// Mental-revert: a watch that refuses the port whenever the failed build lands, settled or not,
/// fails a node whose device settled its port as it opened.
#[test]
#[serial]
fn a_node_whose_failed_first_build_lands_settling_its_port_runs_on() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let (project, node) = a_started_project_feeding_a_node_of(
        &runner,
        project_directory.path(),
        the_node_opening_its_device_once_asked_settling_its_port(),
    );

    the_device_asked_to_open_after_its_first_build_failed(&project, &node);
    let window = the_window_once_it_is(&project, &node, &a_device_window(48_000, 2));
    // Longer than the build takes to land once it settled the port, and than the watch takes to
    // look again, so a refusal it made would show.
    std::thread::sleep(Duration::from_millis(200));
    let still_running = project.wait_until_every_node_is_running(Duration::from_secs(1));
    let diagnostics = project.diagnostics_of_its_nodes();
    runner.shut_down().expect("the engine shuts down");

    assert_eq!(window, a_device_window(48_000, 2));
    still_running.expect("a settled port fails nothing");
    assert!(diagnostics.is_empty(), "nothing failed: {diagnostics:?}");
}
