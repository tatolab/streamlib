// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graphics kernel requested in a node's frame on the limited GPU capability, against a parent
//! that builds it only when the test lets it, or refuses it.

use std::ffi::CString;
use std::sync::Arc;

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule};

use super::gpu_context::PythonGpuContextLimitedAccess;
use super::{GraphicsKernelNotReady, GraphicsKernelRefused};
use crate::python_helper_process_pixel_exchange::{
    DESCRIPTOR_SETS_OF_ONE_GRAPHICS_KERNEL, HelperProcessGpuExchangeClient,
};
use crate::python_node_scope::add_the_node_scope_to;

/// The parent as the helper's exchange client reaches it: a graphics kernel registration waits
/// until `let_the_build_finish` is set, then is answered with a kernel named for its label, or
/// refused for the label `refused`. With `answered_after_any_deadline` set, it is answered
/// later than any wait with a deadline lasts, and such a wait gives up as the bridge's does. Each registration must ask for a descriptor set for every
/// draw of the kernel each batch in flight may hold, or the engine would refuse a batch's second
/// draw, or hold a second batch until the first's work ran.
const STAND_IN_PARENT: &str = r#"
import threading
import time

let_the_build_finish = threading.Event()
answered_after_any_deadline = False
registered = []

def escalate_request_to_parent(op, timeout_seconds=60.0):
    assert op["op"] == "register_graphics_kernel", op
    assert op["descriptor_sets_in_flight"] == DESCRIPTOR_SETS_OF_A_KERNEL, op
    registered.append((op["label"], threading.get_ident()))
    assert let_the_build_finish.wait(5.0), "the test never let the build finish"
    if answered_after_any_deadline and timeout_seconds is not None:
        raise RuntimeError(f"the parent did not answer {op['op']!r} within {timeout_seconds}s")
    if op["label"] == "refused":
        raise RuntimeError("the fragment stage does not compile: no entry point `main`")
    return {
        "result": "ok",
        "handle_id": f"kernel-of:{op['label']}",
        "bindings": [{"name": "albedo", "kind": "sampled_texture"}],
    }

def release_to_parent_without_waiting(release_op):
    raise AssertionError(f"a graphics kernel owes no release: {release_op}")

def run_frames_until(scope, done, timeout_seconds=5.0):
    deadline = time.monotonic() + timeout_seconds
    answered = []
    while True:
        scope.run_frame(lambda: answered.append(done()))
        if answered and answered[-1]:
            return
        assert time.monotonic() < deadline, "the frame loop waited too long"
        time.sleep(0.002)

def requested_in_a_frame(scope, label):
    requests = []
    scope.run_frame(lambda: requests.append(gpu.request_graphics_kernel(
        ["rgba8_unorm"], vertex_source="vertex", fragment_source="fragment", label=label,
    )))
    return requests[0]
"#;

/// Run `source` with the node scope's names, the two request exceptions, the stand-in parent's
/// names and `gpu`, a limited GPU capability whose exchange client reaches that parent, in its
/// globals.
fn run_against_a_stand_in_parent(source: &str) {
    Python::initialize();
    Python::attach(|python| {
        let module = PyModule::new(python, "graphics_kernel_request_under_test").unwrap();
        add_the_node_scope_to(&module).unwrap();
        let globals = PyDict::new(python);
        globals.update(module.dict().as_mapping()).unwrap();
        globals
            .set_item(
                "DESCRIPTOR_SETS_OF_A_KERNEL",
                DESCRIPTOR_SETS_OF_ONE_GRAPHICS_KERNEL,
            )
            .unwrap();
        globals
            .set_item(
                "GraphicsKernelNotReady",
                python.get_type::<GraphicsKernelNotReady>(),
            )
            .unwrap();
        globals
            .set_item(
                "GraphicsKernelRefused",
                python.get_type::<GraphicsKernelRefused>(),
            )
            .unwrap();
        python
            .run(
                &CString::new(STAND_IN_PARENT).unwrap(),
                Some(&globals),
                None,
            )
            .unwrap();
        let exchange_client = Arc::new(HelperProcessGpuExchangeClient::new(
            globals
                .get_item("escalate_request_to_parent")
                .unwrap()
                .unwrap()
                .unbind(),
            globals
                .get_item("release_to_parent_without_waiting")
                .unwrap()
                .unwrap()
                .unbind(),
            "/nonexistent/surface-share-of-a-test",
            Ok([0; 16]),
            "helper:graphics-kernel-request-test".to_string(),
        ));
        let gpu = Bound::new(
            python,
            PythonGpuContextLimitedAccess::new_for_helper_process(Some(exchange_client)),
        )
        .unwrap();
        globals.set_item("gpu", gpu).unwrap();
        if let Err(raised) = python.run(&CString::new(source).unwrap(), Some(&globals), None) {
            raised.print(python);
            panic!("the Python under test raised: {raised}");
        }
    });
}

/// Fail-without-fix: build the kernel on the frame's own thread and the frame waits on a parent
/// that never answers until the test lets it, so the request is never seen building.
#[test]
fn a_kernel_requested_in_a_frame_builds_off_it_and_is_drawn_with_once_ready() {
    run_against_a_stand_in_parent(
        r#"
declared = NodeScopeBeingDeclared()
declared.declare(lambda: None)
scope = declared.start()

request = requested_in_a_frame(scope, "material")
assert request.state == "building", request.state
assert request.refusal is None
try:
    request.kernel()
    raise AssertionError("a kernel still building was handed out")
except GraphicsKernelNotReady:
    pass

let_the_build_finish.set()
run_frames_until(scope, lambda: request.state == "ready")
kernel = request.kernel()
assert kernel is request.kernel(), "every frame draws with the same kernel"
assert kernel.binding_names == ["albedo"]
assert registered[0][0] == "material"
assert registered[0][1] != threading.get_ident(), "the kernel was built on the frame's thread"
"#,
    );
}

/// Fail-without-fix: drop the parent's refusal and the request reads as building forever.
#[test]
fn a_kernel_the_engine_refuses_reads_as_refused_in_the_engines_words() {
    run_against_a_stand_in_parent(
        r#"
declared = NodeScopeBeingDeclared()
declared.declare(lambda: None)
scope = declared.start()

request = requested_in_a_frame(scope, "refused")
let_the_build_finish.set()
run_frames_until(scope, lambda: request.state == "refused")
assert "no entry point `main`" in request.refusal, request.refusal
try:
    request.kernel()
    raise AssertionError("a refused kernel was handed out")
except GraphicsKernelRefused as refused:
    assert "no entry point `main`" in str(refused)
assert request.state == "refused", "reading the refusal leaves it refused"
"#,
    );
}

/// Asking again in a later frame hands back the same request, so a frame that asks every time
/// it runs starts one build.
///
/// Fail-without-fix: build on every ask and the parent is asked to register the kernel once per
/// frame.
#[test]
fn asking_again_for_the_same_kernel_hands_back_the_same_request_and_builds_once() {
    run_against_a_stand_in_parent(
        r#"
declared = NodeScopeBeingDeclared()
declared.declare(lambda: None)
scope = declared.start()

first = requested_in_a_frame(scope, "material")
again = requested_in_a_frame(scope, "material")
other = requested_in_a_frame(scope, "another material")
let_the_build_finish.set()
run_frames_until(scope, lambda: first.state == "ready" and other.state == "ready")
assert again.kernel() is first.kernel(), "the same request reads the same kernel"
assert other.kernel() is not first.kernel()
assert sorted(label for label, _ in registered) == ["another material", "material"], registered
"#,
    );
}

/// A build queued behind the helper's other builds in the parent is answered however long after
/// it was asked, and the frame draws with it then.
///
/// Fail-without-fix: wait on the build under the bridge's bound on an escalate and the answer
/// lands after the wait gave up, so the request reads as refused for good.
#[test]
fn a_kernel_the_parent_builds_after_any_deadline_on_its_ask_is_still_drawn_with() {
    run_against_a_stand_in_parent(
        r#"
declared = NodeScopeBeingDeclared()
declared.declare(lambda: None)
scope = declared.start()

answered_after_any_deadline = True
request = requested_in_a_frame(scope, "material queued behind many")
let_the_build_finish.set()
run_frames_until(scope, lambda: request.state != "building")
assert request.state == "ready", request.refusal
assert request.kernel().binding_names == ["albedo"]
"#,
    );
}
