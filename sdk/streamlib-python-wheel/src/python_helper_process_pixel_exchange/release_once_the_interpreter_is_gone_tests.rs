// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A capsule's deleter can run once the interpreter is gone, dropping the
//! release the surface it held owes the parent.

use std::sync::Arc;

use pyo3::prelude::*;

use super::tensor_steps_taken::steps_taken_over;
use super::{HelperProcessGpuExchangeClient, HelperSurfaceReleaseDebt};

/// End the interpreter a test initialized on this thread, in a process no
/// other test shares.
pub(super) fn end_the_interpreter_of_this_tests_process() {
    // SAFETY: this thread initialized the interpreter, no other uses it, and
    // it attaches the thread it finalizes on.
    let finalized = unsafe {
        pyo3::ffi::PyGILState_Ensure();
        pyo3::ffi::Py_FinalizeEx()
    };
    assert_eq!(finalized, 0, "the interpreter did not end");
}

/// A release owed past the interpreter's end is skipped: the channel to the
/// parent went with the interpreter, and a panic there would abort the
/// process from inside the deleter. The interpreter ends in the test's own
/// process, which no other test shares.
#[test]
fn a_release_owed_once_the_interpreter_is_gone_is_skipped() {
    let surface_id = "released-past-the-interpreter";
    Python::initialize();
    let exchange_client = Python::attach(|python| {
        Arc::new(HelperProcessGpuExchangeClient::new(
            python.None(),
            python.None(),
            "release-past-the-interpreter-under-test",
            Err(streamlib_consumer_rhi::ConsumerRhiError::Configuration(
                "no device is named to a test that only releases".to_string(),
            )),
            "helper:release-past-the-interpreter".to_string(),
        ))
    });
    let release = HelperSurfaceReleaseDebt::owed_through(exchange_client, surface_id);
    end_the_interpreter_of_this_tests_process();

    drop(release);

    assert!(
        steps_taken_over(surface_id).is_empty(),
        "a release was handed over with no interpreter to hand it through"
    );
}
