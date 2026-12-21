// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A host's teardown joins the threads of every bridge it tore down, so none
//! frees GPU memory once the process has gone on to tear the driver down.

use super::*;

use std::io::{BufWriter, Read};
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

/// How long a held build runs on past its bridge's teardown.
const A_BUILD_OUTLASTING_THE_STOP_BY: Duration = Duration::from_millis(400);

/// Longest a test waits for the step a held build is let go after: past it, the
/// build is let go anyway so the test fails on its assertions, not by hanging.
const LONGEST_A_TEST_WAITS_TO_LET_THE_BUILD_GO: Duration = Duration::from_secs(30);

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

    /// Let the held build go [`A_BUILD_OUTLASTING_THE_STOP_BY`] after its
    /// bridge's teardown shuts the socket to `helper_end` down, on a thread of
    /// its own, so the build outlasts a teardown that has already begun. The
    /// thread hands back whether it saw the socket shut down: a read that
    /// failed or ran out of time lets the build go all the same, so the test
    /// fails on that rather than hanging.
    fn let_the_build_go_once_its_bridge_is_torn_down(
        &self,
        helper_end: &UnixStream,
    ) -> std::thread::JoinHandle<bool> {
        let let_the_build_go = self.let_the_build_go.clone();
        let mut helper_end = helper_end.try_clone().expect("clone the helper end");
        helper_end
            .set_read_timeout(Some(LONGEST_A_TEST_WAITS_TO_LET_THE_BUILD_GO))
            .expect("a read timeout");
        std::thread::spawn(move || {
            let mut read_into = [0_u8; 4096];
            let the_socket_was_shut_down = loop {
                match helper_end.read(&mut read_into) {
                    Ok(0) => break true,
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break false,
                }
            };
            if the_socket_was_shut_down {
                std::thread::sleep(A_BUILD_OUTLASTING_THE_STOP_BY);
            }
            let _ = let_the_build_go.send(());
            the_socket_was_shut_down
        })
    }

    /// Let the held build go if nothing else has within
    /// [`LONGEST_A_TEST_WAITS_TO_LET_THE_BUILD_GO`], on a thread of its own,
    /// until the sender handed back is sent on or dropped; the thread hands
    /// back whether it let the build go.
    fn let_the_build_go_if_nothing_else_does(
        &self,
    ) -> (mpsc::Sender<()>, std::thread::JoinHandle<bool>) {
        let let_the_build_go = self.let_the_build_go.clone();
        let (stand_down, told_to_stand_down) = mpsc::channel::<()>();
        let watchdog = std::thread::spawn(move || {
            let it_let_the_build_go = matches!(
                told_to_stand_down.recv_timeout(LONGEST_A_TEST_WAITS_TO_LET_THE_BUILD_GO),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            if it_let_the_build_go {
                let _ = let_the_build_go.send(());
            }
            it_let_the_build_go
        });
        (stand_down, watchdog)
    }

    /// Let the held build go, from whatever thread calls what this hands back.
    fn a_way_to_let_the_build_go(&self) -> impl Fn() + Send + Sync + 'static {
        let let_the_build_go = Mutex::new(self.let_the_build_go.clone());
        move || {
            let _ = let_the_build_go.lock().unwrap().send(());
        }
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

/// A helper stopped while a kernel build runs on its bridge frees the build's
/// GPU memory before its host's teardown returns, so before the process can
/// go on to tear the driver down.
///
/// Fail-without-fix: drop the bridge without joining its threads, and the
/// teardown returns at once; the build, let go after, releases its kernel once
/// the driver's teardown has begun.
#[test]
fn a_helper_stopped_while_a_kernel_build_runs_frees_its_gpu_memory_before_its_teardown_returns() {
    let Some(sandbox) = gpu_sandbox_or_skip(
        "a_helper_stopped_while_a_kernel_build_runs_frees_its_gpu_memory_before_its_teardown_returns",
    ) else {
        return;
    };
    let held = KernelBuildHeldUntilLetGo::new();
    let (mut host, helper_end) = a_host_running_a_kernel_build_held_by(sandbox, &held);

    let letting_the_build_go = held.let_the_build_go_once_its_bridge_is_torn_down(&helper_end);
    host.stop_the_helper_process_on_the_shutdown_ladder();
    held.the_driver_teardown_began.store(true, Ordering::SeqCst);

    let released_once_the_driver_teardown_began = held
        .kernel_released_once_the_driver_teardown_began
        .recv_timeout(LONGEST_A_BRIDGE_TAKES_TO_ROUTE_A_FRAME)
        .expect("the build, finishing after its helper was given up on, releases its kernel");
    assert!(
        !released_once_the_driver_teardown_began,
        "the helper's teardown returned while its bridge's kernel build still ran, and the \
         build freed its kernel's GPU memory once the driver's teardown had begun"
    );
    assert!(
        letting_the_build_go.join().expect("the build is let go"),
        "the bridge's socket to its helper was never shut down"
    );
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

    let letting_the_build_go = held.let_the_build_go_once_its_bridge_is_torn_down(&helper_end);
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
    assert!(
        letting_the_build_go.join().expect("the build is let go"),
        "the bridge's socket to its helper was never shut down"
    );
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
    let (stand_down, watchdog) = held.let_the_build_go_if_nothing_else_does();

    // Let go only once the host reports the thread past its bound, so the
    // build is still held for the whole bound however the test is scheduled.
    let waiting_began = Instant::now();
    let ((), errors) = CapturedTracingEvents::errors_captured_while_telling(
        held.a_way_to_let_the_build_go(),
        || host.join_the_threads_of_every_bridge_it_tore_down(bound),
    );
    let waited = waiting_began.elapsed();
    let _ = stand_down.send(());
    assert!(
        !watchdog.join().expect("the watchdog ends"),
        "the host raised no error while its bridge's kernel build ran past the bound, and \
         waited until the test let the build go"
    );

    assert!(
        waited >= bound,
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
    drop(helper_end);
}
