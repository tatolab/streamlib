// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node that crashes the runtime on demand, for the tests of the failed
//! state. Adding a node of it, which every load of a project naming it does,
//! checks its inputs, and that crashes the process while the file its
//! `crash_while_this_file_exists` input names exists. Compiled into a test
//! build alone.

use std::path::Path;

use streamlib::sdk::context::RuntimeContextLimitedAccess;
use streamlib::sdk::descriptors::NodeClassImportPath;
use streamlib::sdk::error::Result;
use streamlib::sdk::nodes::{Input, NODE_REGISTRY};

/// The value of `crash_with` that crashes the runtime by `raise(SIGSEGV)`.
const RAISE_A_SEGMENTATION_FAULT: &str = "SIGSEGV";

#[streamlib::sdk::node(
    execution = reactive,
    input(
        "crash_while_this_file_exists",
        description = "While this file exists, adding the node crashes the runtime.",
        value = String,
        default = "",
    ),
    input(
        "crash_with",
        description = "The signal the runtime crashes on.",
        value = String,
        default = "SIGSEGV",
        options = ["SIGSEGV", "SIGABRT"],
    ),
)]
fn crash_on_demand_test_node(
    crash_while_this_file_exists: Input<String>,
    crash_with: Input<String>,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    let _ = (crash_while_this_file_exists, crash_with);
    move |_ctx| Ok(())
}

/// Crash the runtime when `input_values`, a node's about to be added, name a file that exists:
/// by `raise(SIGSEGV)`, or by `abort()` when `crash_with` is `SIGABRT`.
fn crash_while_the_file_the_inputs_name_exists(
    _node_name: &str,
    _node_type: &NodeClassImportPath,
    input_values: &serde_json::Map<String, serde_json::Value>,
) -> Result<()> {
    let Some(trigger) = input_values
        .get("crash_while_this_file_exists")
        .and_then(serde_json::Value::as_str)
        .filter(|trigger| !trigger.is_empty() && Path::new(trigger).exists())
    else {
        return Ok(());
    };
    let crash_with = input_values
        .get("crash_with")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(RAISE_A_SEGMENTATION_FAULT);
    tracing::error!(
        "the crash-on-demand test node is armed by {trigger}, and crashes the runtime with \
         {crash_with}"
    );
    if crash_with == RAISE_A_SEGMENTATION_FAULT {
        // SAFETY: `raise` takes a signal number and returns once it is handled.
        unsafe {
            libc::raise(libc::SIGSEGV);
        }
        Ok(())
    } else {
        std::process::abort()
    }
}

/// Register the node on the process-wide registry.
pub(crate) fn register_the_crash_on_demand_test_node() {
    NODE_REGISTRY
        .register_with_a_check_of_each_node_added_for_a_test::<CrashOnDemandTestNode::Node>(
            crash_while_the_file_the_inputs_name_exists,
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_graph_names_the_node_by_its_class_import_path() {
        assert_eq!(
            CrashOnDemandTestNode::node_class_import_path().as_str(),
            "tatolabd::crash_on_demand_test_node::CrashOnDemandTestNode"
        );
    }

    #[test]
    fn inputs_whose_file_is_absent_are_taken_without_a_crash() {
        let input_values = serde_json::json!({
            "crash_while_this_file_exists": "/no/such/crash/trigger",
            "crash_with": "SIGSEGV",
        });
        crash_while_the_file_the_inputs_name_exists(
            "crasher",
            &CrashOnDemandTestNode::node_class_import_path(),
            input_values.as_object().expect("an object"),
        )
        .expect("inputs whose file is absent are taken");
    }
}
