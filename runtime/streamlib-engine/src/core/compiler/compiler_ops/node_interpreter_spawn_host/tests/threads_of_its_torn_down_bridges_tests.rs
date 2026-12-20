// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A host's teardown joins the threads of every bridge it tore down, so none
//! frees GPU memory once the process has gone on to tear the driver down.

use super::*;

use std::io::BufWriter;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use crate::core::compiler::compiler_ops::subprocess_bridge::{
    EscalateRequestDispatch, write_frame,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL;
use crate::core::context::GpuContextLimitedAccess;
use crate::core::test_support::{CapturedTracingEvents, gpu_sandbox_or_skip};

/// Longest the bridge may take to route a build to its worker, or a held build
/// to release its kernel once let go.
const LONGEST_A_BRIDGE_TAKES_TO_ROUTE_A_FRAME: Duration = Duration::from_secs(5);

/// How long a held build runs on past the start of its stream's stop.
const A_BUILD_OUTLASTING_THE_STOP_BY: Duration = Duration::from_millis(400);

/// A stand-in for the engine's dispatch: a compute kernel build is held until
/// the test lets it go, and the release of the kernel it registered — the GPU
/// memory a build finishing after its helper was given up on frees — notes
/// whether the driver's teardown had begun.
struct KernelBuildHeldUntilLetGo {
    escalate_request_dispatch: EscalateRequestDispatch,
    let_the_build_go: mpsc::Sender<()>,
    build_started: mpsc::Receiver<()>,
    kernel_released_once_the_driver_teardown_began: mpsc::Receiver<bool>,
    the_driver_teardown_began: Arc<AtomicBool>,
}

impl KernelBuildHeldUntilLetGo {
    fn new() -> Self {
        let (let_the_build_go, build_gate) = mpsc::channel::<()>();
        let build_gate = Mutex::new(build_gate);
        let (build_started_tx, build_started) = mpsc::channel();
        let build_started_tx = Mutex::new(build_started_tx);
        let (kernel_released_tx, kernel_released_once_the_driver_teardown_began) = mpsc::channel();
        let kernel_released_tx = Mutex::new(kernel_released_tx);
        let the_driver_teardown_began = Arc::new(AtomicBool::new(false));
        let driver_teardown_seen_by_the_release = Arc::clone(&the_driver_teardown_began);
        let escalate_request_dispatch: EscalateRequestDispatch = Arc::new(move |frame| {
            let op = frame.get("op").and_then(|op| op.as_str()).unwrap_or("");
            let request_id = frame["request_id"].as_str().unwrap_or("").to_string();
            if op == "release_handle" {
                let _ = kernel_released_tx
                    .lock()
                    .unwrap()
                    .send(driver_teardown_seen_by_the_release.load(Ordering::SeqCst));
            } else if op == ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL {
                let _ = build_started_tx.lock().unwrap().send(());
                let _ = build_gate.lock().unwrap().recv();
            }
            Some(serde_json::json!({
                "rpc": "escalate_response",
                "request_id": request_id,
                "result": "ok",
                "handle_id": format!("kernel-of-{request_id}"),
            }))
        });
        Self {
            escalate_request_dispatch,
            let_the_build_go,
            build_started,
            kernel_released_once_the_driver_teardown_began,
            the_driver_teardown_began,
        }
    }

    /// Let the held build go `after` from now, on a thread of its own.
    fn let_the_build_go_after(&self, after: Duration) -> std::thread::JoinHandle<()> {
        let let_the_build_go = self.let_the_build_go.clone();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            let _ = let_the_build_go.send(());
        })
    }
}

/// A test host whose bridge answers each escalate through `held`, with a
/// compute kernel build from its helper already running on the kernel build
/// worker; the helper's end of the socket is handed back, held open.
fn a_host_running_a_kernel_build_held_by(
    sandbox: GpuContextLimitedAccess,
    held: &KernelBuildHeldUntilLetGo,
) -> (NodeInterpreterSpawnHost, UnixStream) {
    let (parent_end, helper_end) = UnixStream::pair().expect("socketpair");
    let escalate_request_dispatch = Arc::clone(&held.escalate_request_dispatch);
    let bridge = SubprocessBridge::answering_each_escalate_through(
        parent_end,
        None,
        sandbox,
        "Pblur".to_string(),
        WhatAHelperPlacedNodeReaches::default(),
        None,
        |_, _, _, _| escalate_request_dispatch,
    )
    .expect("the bridge starts");
    let mut host = spawn_host_for_test();
    host.bridge = Some(bridge);

    let mut helper_end_writer =
        BufWriter::new(helper_end.try_clone().expect("clone the helper end"));
    write_frame(
        &mut helper_end_writer,
        &serde_json::json!({
            "rpc": "escalate_request",
            "op": ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL,
            "request_id": "r-build",
        }),
    )
    .expect("the helper sends its build");
    held.build_started
        .recv_timeout(LONGEST_A_BRIDGE_TAKES_TO_ROUTE_A_FRAME)
        .expect("the build reaches the kernel build worker");
    (host, helper_end)
}

/// A stream stopped while a kernel build runs on its bridge frees the build's
/// GPU memory before its host's teardown returns, so before the process can
/// go on to tear the driver down.
///
/// Fail-without-fix: drop the bridge without joining its threads, and the
/// teardown returns at once; the build, let go after, releases its kernel once
/// the driver's teardown has begun.
#[test]
fn a_stream_stopped_while_a_kernel_build_runs_frees_its_gpu_memory_before_its_teardown_returns() {
    let Some(sandbox) = gpu_sandbox_or_skip(
        "a_stream_stopped_while_a_kernel_build_runs_frees_its_gpu_memory_before_its_teardown_returns",
    ) else {
        return;
    };
    let held = KernelBuildHeldUntilLetGo::new();
    let (mut host, helper_end) = a_host_running_a_kernel_build_held_by(sandbox, &held);

    let letting_the_build_go = held.let_the_build_go_after(A_BUILD_OUTLASTING_THE_STOP_BY);
    host.stop_the_helper_process_on_the_shutdown_ladder();
    held.the_driver_teardown_began.store(true, Ordering::SeqCst);

    let released_once_the_driver_teardown_began = held
        .kernel_released_once_the_driver_teardown_began
        .recv_timeout(LONGEST_A_BRIDGE_TAKES_TO_ROUTE_A_FRAME)
        .expect("the build, finishing after its helper was given up on, releases its kernel");
    assert!(
        !released_once_the_driver_teardown_began,
        "the stream's teardown returned while its bridge's kernel build still ran, and the \
         build freed its kernel's GPU memory once the driver's teardown had begun"
    );
    letting_the_build_go.join().expect("the build is let go");
    drop(helper_end);
}

/// A setup that failed while a kernel build runs on its bridge frees the
/// build's GPU memory before the host lets go: a node whose setup failed is
/// never torn down, so nothing else joins the bridge's threads.
///
/// Fail-without-fix: leave the threads its failed setup tore down unjoined,
/// and the build, let go after, releases its kernel once the driver's teardown
/// has begun.
#[test]
fn a_setup_that_failed_while_a_kernel_build_runs_frees_its_gpu_memory_before_it_returns() {
    let Some(sandbox) = gpu_sandbox_or_skip(
        "a_setup_that_failed_while_a_kernel_build_runs_frees_its_gpu_memory_before_it_returns",
    ) else {
        return;
    };
    let held = KernelBuildHeldUntilLetGo::new();
    let (mut host, helper_end) = a_host_running_a_kernel_build_held_by(sandbox, &held);

    let letting_the_build_go = held.let_the_build_go_after(A_BUILD_OUTLASTING_THE_STOP_BY);
    let set_up = host.set_up_holding_every_later_link_until_the_setup_command_goes_out(|host| {
        host.take_the_helper_process_group_down();
        Err(Error::Runtime("its helper refused its setup".to_string()))
    });
    assert!(set_up.is_err(), "the stand-in setup fails");
    held.the_driver_teardown_began.store(true, Ordering::SeqCst);

    let released_once_the_driver_teardown_began = held
        .kernel_released_once_the_driver_teardown_began
        .recv_timeout(LONGEST_A_BRIDGE_TAKES_TO_ROUTE_A_FRAME)
        .expect("the build, finishing after its helper was given up on, releases its kernel");
    assert!(
        !released_once_the_driver_teardown_began,
        "the failed setup returned while its bridge's kernel build still ran, and the build \
         freed its kernel's GPU memory once the driver's teardown had begun"
    );
    letting_the_build_go.join().expect("the build is let go");
    drop(helper_end);
}

/// A bridge thread still running past the host's bound is named in an error,
/// with the node it served, and waited on all the same, so the host's thread
/// is left for the engine to abandon rather than reporting a clean teardown.
///
/// Fail-without-fix: leave the bridge's threads unjoined, and the wait returns
/// at once with nothing reported.
#[test]
fn a_bridge_thread_outliving_its_hosts_bound_is_named_and_still_waited_on() {
    let Some(sandbox) = gpu_sandbox_or_skip(
        "a_bridge_thread_outliving_its_hosts_bound_is_named_and_still_waited_on",
    ) else {
        return;
    };
    let held = KernelBuildHeldUntilLetGo::new();
    let (mut host, helper_end) = a_host_running_a_kernel_build_held_by(sandbox, &held);
    let bound = Duration::from_millis(200);
    host.tear_its_bridge_down();

    let waiting_began = Instant::now();
    let letting_the_build_go = held.let_the_build_go_after(bound + A_BUILD_OUTLASTING_THE_STOP_BY);
    let ((), errors) = CapturedTracingEvents::errors_captured_while(|| {
        host.join_the_threads_of_every_bridge_it_tore_down(bound)
    });
    let waited = waiting_began.elapsed();

    assert!(
        waited >= bound + A_BUILD_OUTLASTING_THE_STOP_BY,
        "the host stopped waiting after {waited:?}, while its bridge's kernel build still ran"
    );
    let names_the_build_worker_and_its_node = |error: &&String| {
        error.contains("`br-bld-") && error.contains("BlurNode") && error.contains("Pblur")
    };
    assert!(
        errors
            .iter()
            .any(|error| names_the_build_worker_and_its_node(&error)),
        "no error named the kernel build worker that outlived the bound and its node: {errors:?}"
    );
    letting_the_build_go.join().expect("the build is let go");
    drop(helper_end);
}
