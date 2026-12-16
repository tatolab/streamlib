// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper's order of a rewrite of a tensor it acquired, as the parent is
//! asked it: a one-off's order names the tensor and whether the rewrite
//! begins or ends, and waits past the engine's own bound on its wait for the
//! GPU; a pool slot's asks the parent nothing.

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::parent_and_surface_share_round_trips::AN_OP_WAITING_ON_THE_GPU_IS_WAITED_ON_AT_MOST;
use super::{HelperProcessGpuExchangeClient, TensorRewrite};

/// A stand-in for the bridge's `request_from_parent` that records each op it
/// is asked and the timeout it was asked under, and answers each one.
const RECORDING_PARENT_SOURCE: &std::ffi::CStr = c"
class RecordingParent:
    def __init__(self):
        self.asked = []

    def __call__(self, op, timeout_seconds=None):
        self.asked.append((dict(op), timeout_seconds))
        return {'handle_id': op.get('surface_id')}
";

fn a_recording_parent(python: Python<'_>) -> Py<PyAny> {
    PyModule::from_code(
        python,
        RECORDING_PARENT_SOURCE,
        c"recording_parent.py",
        c"recording_parent",
    )
    .expect("the fake parent's source compiles")
    .getattr("RecordingParent")
    .expect("the module defines it")
    .call0()
    .expect("the fake parent constructs")
    .unbind()
}

fn a_client_asking(python: Python<'_>, parent: &Py<PyAny>) -> HelperProcessGpuExchangeClient {
    HelperProcessGpuExchangeClient::new(
        parent.clone_ref(python),
        python.None(),
        "storage-buffer-rewrite-order-under-test",
        Err(streamlib_consumer_rhi::ConsumerRhiError::Configuration(
            "no device is named to a test that asks the parent only".to_string(),
        )),
        "helper:storage-buffer-rewrite-order".to_string(),
    )
}

/// Each op the fake parent was asked, as `(op, timeout_seconds)`.
fn asked<'py>(python: Python<'py>, parent: &Py<PyAny>) -> Vec<(Bound<'py, PyDict>, Option<f64>)> {
    parent
        .bind(python)
        .getattr("asked")
        .expect("the fake parent records what it was asked")
        .extract()
        .expect("each record is an op and a timeout")
}

#[test]
fn a_one_off_tensors_rewrite_names_it_and_waits_past_the_engines_bound() {
    Python::initialize();
    Python::attach(|python| {
        let parent = a_recording_parent(python);
        let client = a_client_asking(python, &parent);

        client
            .order_a_tensor_rewrite(python, "a-one-off-tensor", true, TensorRewrite::Begins)
            .expect("the parent answers the order as it begins");
        client
            .order_a_tensor_rewrite(python, "a-one-off-tensor", true, TensorRewrite::Ends)
            .expect("the parent answers the order as it ends");

        let asked = asked(python, &parent);
        let ops: Vec<(String, String, String)> = asked
            .iter()
            .map(|(op, _)| {
                let field = |name: &str| -> String {
                    op.get_item(name)
                        .expect("the op is a dict")
                        .unwrap_or_else(|| panic!("the op names no {name}"))
                        .extract()
                        .expect("a string")
                };
                (field("op"), field("rewrite"), field("surface_id"))
            })
            .collect();
        assert_eq!(
            ops,
            ["begins", "ends"].map(|rewrite| (
                "order_a_storage_buffer_rewrite".to_string(),
                rewrite.to_string(),
                "a-one-off-tensor".to_string(),
            )),
        );
        let engine_bound = streamlib_consumer_rhi::LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE;
        for (_, timeout_seconds) in &asked {
            let timeout_seconds =
                timeout_seconds.expect("the order names the timeout it waits under");
            assert_eq!(
                timeout_seconds,
                AN_OP_WAITING_ON_THE_GPU_IS_WAITED_ON_AT_MOST.as_secs_f64()
            );
            assert!(
                timeout_seconds > engine_bound.as_secs_f64(),
                "the helper gives up on the order after {timeout_seconds}s, before the engine's \
                 own wait of {engine_bound:?} is refused by name"
            );
        }
    });
}

#[test]
fn a_pool_slots_rewrite_asks_the_parent_nothing() {
    Python::initialize();
    Python::attach(|python| {
        let parent = a_recording_parent(python);
        let client = a_client_asking(python, &parent);

        client
            .order_a_tensor_rewrite(python, "a-pool-slot#3", false, TensorRewrite::Begins)
            .expect("a pool slot's order needs no parent");
        client
            .order_a_tensor_rewrite(python, "a-pool-slot#3", false, TensorRewrite::Ends)
            .expect("a pool slot's order needs no parent");

        assert!(
            asked(python, &parent).is_empty(),
            "a pool slot's rewrite asked the parent"
        );
    });
}
