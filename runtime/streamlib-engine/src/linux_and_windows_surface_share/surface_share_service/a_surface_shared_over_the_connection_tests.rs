// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The service reached the way every system's clients reach it.

use std::fs::File;
use std::io::{Read as _, Seek as _, Write as _};

use streamlib_surface_client::{
    MAX_SURFACE_SHARE_HANDLES, SurfaceShareConnection, connect_to_surface_share,
    lend_a_surface_share_handle, send_request_with_handles,
};

use super::*;

/// A service listening until this drops.
struct ServiceUnderTest {
    service: SurfaceShareService,
    state: SurfaceShareState,
    #[cfg(target_os = "linux")]
    _socket_directory: tempfile::TempDir,
}

impl ServiceUnderTest {
    fn started() -> Self {
        let state = SurfaceShareState::new();
        #[cfg(target_os = "linux")]
        let socket_directory =
            crate::core::test_support::a_temporary_directory_at_owner_only_mode()
                .expect("a directory for the socket");
        #[cfg(target_os = "linux")]
        let service_path = socket_directory.path().join("surface-share.sock");
        #[cfg(target_os = "windows")]
        let service_path =
            streamlib_runtime_client_contract::windows_named_pipe_stream::a_pipe_path_no_other_process_guesses(
                "streamlib-surface-share-test",
            );
        let mut service = SurfaceShareService::new(state.clone(), service_path);
        service.start().expect("the service listens");
        Self {
            service,
            state,
            #[cfg(target_os = "linux")]
            _socket_directory: socket_directory,
        }
    }

    fn connect(&self) -> SurfaceShareConnection {
        connect_to_surface_share(&self.service.service_path).expect("the service answers")
    }
}

fn a_handle_to_a_file_holding(contents: &str) -> OwnedSurfaceShareHandle {
    let mut file = tempfile::tempfile().expect("a temporary file");
    file.write_all(contents.as_bytes()).expect("it is written");
    file.into()
}

fn contents_of(handle: OwnedSurfaceShareHandle) -> String {
    let mut file = File::from(handle);
    file.rewind().expect("the file is read from its start");
    let mut contents = String::new();
    file.read_to_string(&mut contents).expect("it is read");
    contents
}

fn ask(
    connection: &SurfaceShareConnection,
    request: serde_json::Value,
    handles: &[OwnedSurfaceShareHandle],
) -> (serde_json::Value, Vec<OwnedSurfaceShareHandle>) {
    let lent: Vec<_> = handles.iter().map(lend_a_surface_share_handle).collect();
    send_request_with_handles(connection, &request, &lent, MAX_SURFACE_SHARE_HANDLES)
        .expect("the service replies")
}

fn a_registration_of(surface_id: &str) -> serde_json::Value {
    serde_json::json!({
        "op": "register",
        "surface_id": surface_id,
        "runtime_id": "a-runtime",
        "width": 4,
        "height": 2,
        "format": "bgra32",
        "resource_type": "pixel_buffer",
        "handle_type": "opaque_fd",
        "vk_memory_type_index": 1,
        "exporting_device_uuid": "00112233445566778899aabbccddeeff",
        "plane_sizes": [32],
        "plane_offsets": [0],
        "has_produce_done_fd": true,
        "has_consume_done_fd": true,
    })
}

#[test]
fn every_checkout_opens_the_registered_memory_and_timelines_again_in_the_order_they_were_given() {
    let under_test = ServiceUnderTest::started();
    let registrant = under_test.connect();
    let (answer, _) = ask(
        &registrant,
        a_registration_of("a-surface"),
        &["memory", "produce_done", "consume_done"].map(a_handle_to_a_file_holding),
    );
    assert_eq!(answer["success"], true);

    let importer = under_test.connect();
    for _checkout in 0..2 {
        let (reply, handles) = ask(
            &importer,
            serde_json::json!({"op": "check_out", "surface_id": "a-surface"}),
            &[],
        );

        assert_eq!(reply["width"], 4, "{reply}");
        let contents: Vec<_> = handles.into_iter().map(contents_of).collect();
        assert_eq!(contents, ["memory", "produce_done", "consume_done"]);
    }
}

/// Stands in for the engine's GPU, which handed every surface to the process `writer` to write.
#[cfg(target_os = "windows")]
struct EngineGpuWhoseSurfacesAreWrittenBy {
    writer: u32,
}

#[cfg(target_os = "windows")]
impl crate::linux_and_windows_surface_share::EngineGpuOfTheSurfaces
    for EngineGpuWhoseSurfacesAreWrittenBy
{
    fn wait_for_every_write_submitted_to_the_surface(
        &self,
        _surface_id: &str,
    ) -> crate::core::error::Result<Option<streamlib_consumer_rhi::VulkanLayout>> {
        Ok(None)
    }

    fn whether_the_process_acquired_the_surface_to_write(
        &self,
        _surface_id: &str,
        process_id: Option<u32>,
    ) -> Option<bool> {
        Some(process_id == Some(self.writer))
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

/// The right to write a file stands in for the right to signal a timeline: neither is among the
/// rights of a handle that only waits.
#[cfg(target_os = "windows")]
#[test]
fn only_the_process_that_acquired_a_surface_to_write_is_given_a_produce_done_it_can_signal() {
    const NO_PROCESS: u32 = 0;
    for (writer, may_signal) in [(std::process::id(), true), (NO_PROCESS, false)] {
        let under_test = ServiceUnderTest::started();
        under_test.state.reach_the_engine_gpu(std::sync::Arc::new(
            EngineGpuWhoseSurfacesAreWrittenBy { writer },
        ));
        let connection = under_test.connect();
        ask(
            &connection,
            a_registration_of("a-surface"),
            &["memory", "produce_done", "consume_done"].map(a_handle_to_a_file_holding),
        );

        let (_, handles) = ask(
            &connection,
            serde_json::json!({"op": "check_out", "surface_id": "a-surface"}),
            &[],
        );

        let can_be_written: Vec<_> = handles
            .into_iter()
            .map(|handle| File::from(handle).write_all(b"signaled").is_ok())
            .collect();
        assert_eq!(can_be_written, [true, may_signal, true]);
    }
}

#[test]
fn a_checkout_after_the_surface_is_released_is_refused_with_no_handle() {
    let under_test = ServiceUnderTest::started();
    let connection = under_test.connect();
    ask(
        &connection,
        a_registration_of("a-surface"),
        &["memory", "produce_done", "consume_done"].map(a_handle_to_a_file_holding),
    );
    assert!(under_test.state.release_surface("a-surface", "a-runtime"));

    let (reply, handles) = ask(
        &connection,
        serde_json::json!({"op": "check_out", "surface_id": "a-surface"}),
        &[],
    );

    assert!(reply["error"].is_string(), "{reply}");
    assert!(handles.is_empty());
}

#[test]
fn a_stopped_service_takes_no_connection() {
    let mut under_test = ServiceUnderTest::started();
    under_test.service.stop();

    assert!(connect_to_surface_share(&under_test.service.service_path).is_err());
}
