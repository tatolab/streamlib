// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

use std::ffi::OsStr;
use std::ffi::OsString;
#[cfg(unix)]
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use streamlib_ipc_types::FUNCTION_NODE_CALLS_OVERRUNNING_THE_FRAME_INTERVAL_BEFORE_IT_IS_NAMED;

use crate::core::child_process_lifetime::{
    a_child_process_has_exited_without_being_reaped,
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours,
    give_the_child_no_descriptor_beyond_stdio,
};
use crate::core::compiler::compiler_ops::subprocess_bridge::{
    ENGINE_BUILD_ID, EscalateTransport, HelperProcessShutdownCommand,
};
use crate::core::context::{
    CAPTURE_DEVICE_ACCESS_PROMPTING_ENVIRONMENT_VARIABLE, CaptureDeviceAccessPrompting,
};
use crate::core::descriptors::NodeDescriptor;
use crate::core::error::Error;
use crate::core::execution::{ExecutionConfig, ProcessExecution};
use crate::core::graph::{
    FunctionNodePromotedToItsOwnProcessComponent, GraphNode, GraphNodeWithComponents,
    HowItsHelpersRanAFunctionNode,
};
use crate::core::media_clock::MediaClock;
use crate::core::nodes::DynGeneratedNode;
use crate::core::runtime::{ProjectEnvironment, ShutdownEscalationOfOneProject};

#[cfg(target_os = "linux")]
mod a_texture_a_helper_acquires_is_recorded_under_its_process_tests;
mod helper_process_command_and_wiring_tests;
#[cfg(unix)]
mod helper_process_lifetime_tests;
#[cfg(unix)]
mod threads_of_its_torn_down_bridges_tests;

/// Read a built command's environment back as pairs, so a test can assert
/// what a child would inherit without starting one.
fn environment_of(command: &Command) -> Vec<(String, String)> {
    command
        .get_envs()
        .filter_map(|(name, value)| {
            Some((
                name.to_string_lossy().into_owned(),
                value?.to_string_lossy().into_owned(),
            ))
        })
        .collect()
}

fn value_of<'a>(environment: &'a [(String, String)], name: &str) -> Option<&'a str> {
    environment
        .iter()
        .find(|(entry_name, _)| entry_name == name)
        .map(|(_, value)| value.as_str())
}

/// The project environment every test host launches in.
fn project_environment_for_test() -> ProjectEnvironment {
    ProjectEnvironment {
        project_directory: PathBuf::from("/home/someone/my_app"),
        interpreter: PathBuf::from("/home/someone/my_app/.venv/bin/python"),
    }
}

const LEND_DIRECTORY_FOR_TEST: &str = "/opt/tatolab/lib/tatolab/lend";

/// The project every test host belongs to.
fn the_project_a_test_helper_belongs_to() -> LoadedProjectAHelperProcessBelongsTo {
    LoadedProjectAHelperProcessBelongsTo {
        project_tag: crate::core::runtime::LoadedProjectTag::next_in_this_process()
            .expect("a fresh project tag"),
        shutdown_escalation: ShutdownEscalationOfOneProject::default(),
        kernel_builds_left_running: Default::default(),
    }
}

fn spawn_host_for_test() -> NodeInterpreterSpawnHost {
    spawn_host_for_test_driven_in(ProcessExecution::Reactive)
}

fn spawn_host_for_test_driven_in(
    child_process_execution: ProcessExecution,
) -> NodeInterpreterSpawnHost {
    let import_path =
        crate::core::descriptors::NodeClassImportPath::new("my_app.filters:BlurNode").unwrap();
    let node = GraphNode::new(
        import_path.clone(),
        None,
        "BlurNode",
        serde_json::Map::new(),
        vec![],
        vec![],
    );
    let mut host = spawn_host_for_graph_node(
        "my_app.filters:BlurNode",
        &NodeDescriptor::new(
            crate::core::descriptors::NodeClassShortName::new("BlurNode").unwrap(),
            import_path,
            "a test double",
        ),
        ExecutionConfig::new(child_process_execution),
        &node,
        &project_environment_for_test(),
        Path::new(LEND_DIRECTORY_FOR_TEST),
        the_project_a_test_helper_belongs_to(),
    );
    host.node_run_id = "Pblur".to_string();
    host
}

/// A setup its helper answered with why the device refused is the device's refusal, so the node
/// fails as its device's kind; a setup refused for any other reason stays the setup's.
///
/// Mental revert: read every refused setup as a runtime error, and a camera another program
/// holds fails its node as `node_setup_refused`.
#[test]
fn a_setup_its_helper_answered_as_its_devices_refusal_is_refused_by_the_device() {
    for why in WhyTheDeviceRefused::EVERY {
        let refusal = refusal_of_a_setup_its_helper_answered(
            "Camera",
            &serde_json::json!({
                "rpc": "error",
                "error": "/dev/video0 refused\nTraceback (most recent call last): ...",
                "device_refused": why.as_python_spells_it(),
                "device_refused_words": "/dev/video0 refused",
            }),
        );
        let Error::DeviceRefused(device_refusal) = refusal else {
            panic!("{why:?}: the device's refusal, not {refusal:?}");
        };
        assert_eq!(device_refusal.why, why);
        assert_eq!(
            device_refusal.words, "[Camera] /dev/video0 refused",
            "the device's words, without the traceback"
        );
    }
    for reply in [
        serde_json::json!({"rpc": "error", "error": "it raised"}),
        serde_json::json!({"rpc": "error", "error": "it raised", "device_refused": "unplugged", "device_refused_words": "it raised"}),
    ] {
        assert!(
            matches!(
                refusal_of_a_setup_its_helper_answered("Camera", &reply),
                Error::Runtime(_)
            ),
            "{reply}"
        );
    }
}
