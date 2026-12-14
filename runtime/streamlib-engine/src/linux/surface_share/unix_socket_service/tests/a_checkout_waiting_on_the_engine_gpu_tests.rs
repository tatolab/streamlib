// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A checkout the engine holds back until its surface is written hands out
//! the registration it began on, as it stands after the wait, or nothing.

use std::sync::mpsc;
use std::time::Duration;

use super::*;

/// How long the test waits for the checkout to reach, or leave, the engine's
/// wait before it gives up on it.
const A_CHECKOUT_PROGRESSES_WITHIN: Duration = Duration::from_secs(30);
const SURFACE_ID: &str = "surface-checked-out-while-written";
const RUNTIME_ID: &str = "engine-under-test";

/// Stands in for the engine's GPU: each checkout's wait tells the test it has
/// begun, then holds until the test lets it go, and answers `layout_written`.
struct EngineGpuHoldingEachCheckoutBack {
    checkout_waits: parking_lot::Mutex<mpsc::Sender<()>>,
    let_go: parking_lot::Mutex<mpsc::Receiver<()>>,
    layout_written: Option<streamlib_consumer_rhi::VulkanLayout>,
}

impl EngineGpuOfTheSurfaces for EngineGpuHoldingEachCheckoutBack {
    fn wait_for_every_write_submitted_to_the_surface(
        &self,
        _surface_id: &str,
    ) -> crate::core::error::Result<Option<streamlib_consumer_rhi::VulkanLayout>> {
        self.checkout_waits
            .lock()
            .send(())
            .expect("the test hears the checkout wait");
        self.let_go
            .lock()
            .recv_timeout(A_CHECKOUT_PROGRESSES_WITHIN)
            .expect("the test lets the checkout go");
        Ok(self.layout_written)
    }

    fn surface_share_id_a_viewer_reads_the_frame_through(
        &self,
        frame_id: &str,
        _read_by: ViewedFrameReadBy,
        _layout_the_producer_left_the_frame_in: Option<streamlib_consumer_rhi::VulkanLayout>,
    ) -> crate::core::error::Result<String> {
        Ok(frame_id.to_string())
    }
}

/// The service, its state, an engine GPU holding each checkout back that
/// answers `layout_written`, the channel each checkout's wait reports on and
/// the one that lets it go.
fn a_service_whose_checkouts_the_engine_holds_back(
    layout_written: Option<streamlib_consumer_rhi::VulkanLayout>,
) -> (
    (TempDir, PathBuf, UnixSocketSurfaceService),
    SurfaceShareState,
    mpsc::Receiver<()>,
    mpsc::Sender<()>,
) {
    let (checkout_waits, checkout_waiting) = mpsc::channel();
    let (let_go, held) = mpsc::channel();
    let state = SurfaceShareState::new();
    state.reach_the_engine_gpu(Arc::new(EngineGpuHoldingEachCheckoutBack {
        checkout_waits: parking_lot::Mutex::new(checkout_waits),
        let_go: parking_lot::Mutex::new(held),
        layout_written,
    }));
    (
        started_service(state.clone()),
        state,
        checkout_waiting,
        let_go,
    )
}

/// Register `SURFACE_ID` over `stream` with one memfd holding `contents`.
fn register_the_surface_holding(stream: &UnixStream, contents: &[u8]) {
    let plane_fd = make_memfd_with(contents);
    let (response, _) = send_request_with_fds(
        stream,
        &serde_json::json!({
            "op": "register",
            "surface_id": SURFACE_ID,
            "runtime_id": RUNTIME_ID,
            "width": 4,
            "height": 4,
            "format": "bgra8_unorm",
            "resource_type": "pixel_buffer",
        }),
        &[plane_fd],
        0,
    )
    .expect("register request");
    unsafe { libc::close(plane_fd) };
    assert!(response.get("error").is_none(), "{response:?}");
}

/// Check `SURFACE_ID` out on a connection of its own, answering the reply and
/// the bytes each handed fd holds.
fn check_the_surface_out(socket_path: &std::path::Path) -> (serde_json::Value, Vec<Vec<u8>>) {
    let reader = connect_to_surface_share_socket(socket_path).expect("the reader connects");
    let (response, fds) = send_request_with_fds(
        &reader,
        &serde_json::json!({"op": "check_out", "surface_id": SURFACE_ID}),
        &[],
        MAX_DMA_BUF_PLANES,
    )
    .expect("check_out request");
    (response, fds.into_iter().map(read_all_from_fd).collect())
}

/// Run a checkout while `while_it_waits` acts on the table, then let the
/// checkout's wait go; answers what the checkout was handed.
fn check_out_while(
    socket_path: &std::path::Path,
    checkout_waiting: &mpsc::Receiver<()>,
    let_go: &mpsc::Sender<()>,
    while_it_waits: impl FnOnce(),
) -> (serde_json::Value, Vec<Vec<u8>>) {
    std::thread::scope(|scope| {
        let checkout = scope.spawn(|| check_the_surface_out(socket_path));
        checkout_waiting
            .recv_timeout(A_CHECKOUT_PROGRESSES_WITHIN)
            .expect("the checkout reaches the engine's wait");
        while_it_waits();
        let_go.send(()).expect("the checkout is let go");
        checkout.join().expect("the checkout's thread")
    })
}

/// A surface released while its checkout waits for its writes is not handed
/// out: the checkout is refused by name, with no fd, rather than duplicating a
/// handle the release closed.
#[test]
fn a_surface_released_while_its_checkout_waits_is_not_handed_out() {
    let (service, state, checkout_waiting, let_go) =
        a_service_whose_checkouts_the_engine_holds_back(None);
    let (_socket_dir, socket_path, mut service) = service;
    let engine = connect_to_surface_share_socket(&socket_path).expect("the engine connects");
    register_the_surface_holding(&engine, b"the registration checked out");

    let (response, handed) = check_out_while(&socket_path, &checkout_waiting, &let_go, || {
        assert!(state.release_surface(SURFACE_ID, RUNTIME_ID));
    });

    assert!(
        response
            .get("error")
            .and_then(|error| error.as_str())
            .is_some_and(|error| error.contains("was released while its checkout waited")),
        "{response:?}"
    );
    assert!(handed.is_empty(), "the refusal handed out {handed:?}");
    drop(engine);
    service.stop();
}

/// A surface registered anew under the same id while its checkout waits for
/// the writes of the registration before is not handed out: what was waited
/// for is not what the fds would name.
#[test]
fn a_surface_registered_anew_while_its_checkout_waits_is_not_handed_out() {
    let (service, state, checkout_waiting, let_go) =
        a_service_whose_checkouts_the_engine_holds_back(None);
    let (_socket_dir, socket_path, mut service) = service;
    let engine = connect_to_surface_share_socket(&socket_path).expect("the engine connects");
    register_the_surface_holding(&engine, b"the registration checked out");

    let (response, handed) = check_out_while(&socket_path, &checkout_waiting, &let_go, || {
        assert!(state.release_surface(SURFACE_ID, RUNTIME_ID));
        register_the_surface_holding(&engine, b"the registration made anew");
    });

    assert!(
        response
            .get("error")
            .and_then(|error| error.as_str())
            .is_some_and(|error| error.contains("was registered anew while its checkout waited")),
        "{response:?}"
    );
    assert!(handed.is_empty(), "the refusal handed out {handed:?}");
    drop(engine);
    service.stop();
}

/// A checkout the engine held back until a write was done answers the layout
/// that write left the surface in, even where the table still holds the
/// layout published before it.
#[test]
fn a_checkout_answers_the_layout_of_the_write_it_waited_for() {
    const SHADER_READ_ONLY_OPTIMAL: i32 = 5;
    let (service, _state, checkout_waiting, let_go) =
        a_service_whose_checkouts_the_engine_holds_back(Some(
            streamlib_consumer_rhi::VulkanLayout(SHADER_READ_ONLY_OPTIMAL),
        ));
    let (_socket_dir, socket_path, mut service) = service;
    let engine = connect_to_surface_share_socket(&socket_path).expect("the engine connects");
    register_the_surface_holding(&engine, b"the registration checked out");

    let (response, handed) = check_out_while(&socket_path, &checkout_waiting, &let_go, || {});

    assert_eq!(
        response
            .get("current_image_layout")
            .and_then(|layout| layout.as_i64()),
        Some(i64::from(SHADER_READ_ONLY_OPTIMAL)),
        "{response:?}"
    );
    assert_eq!(handed, vec![b"the registration checked out".to_vec()]);
    drop(engine);
    service.stop();
}
