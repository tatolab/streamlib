// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_surface_client::{AcceptedSurfaceShareConnection, SurfaceShareListener};

use super::*;

/// A pool slot import stands in for the importer's own.
type PoolSlotImportUnderTest = Arc<u32>;

/// An importer's connection to a service that hands its one client to `serve`. The directory holds
/// the service's socket on Linux.
fn a_connection_to_a_service<Served: Send + 'static>(
    serve: impl FnOnce(AcceptedSurfaceShareConnection) -> Served + Send + 'static,
) -> (
    SurfaceShareConnectionOfThisImporter<PoolSlotImportUnderTest>,
    std::thread::JoinHandle<Served>,
    tempfile::TempDir,
) {
    let socket_directory = tempfile::tempdir().expect("a socket directory");
    #[cfg(target_os = "linux")]
    let service_path = socket_directory.path().join("surface-share.sock");
    #[cfg(target_os = "windows")]
    let service_path = std::path::PathBuf::from(format!(
        r"\\.\pipe\tatolab-frame-import-test-{}",
        socket_directory
            .path()
            .file_name()
            .expect("a directory name")
            .display()
    ));
    let (listening, wait_until_listening) = std::sync::mpsc::channel();
    let service = std::thread::spawn({
        let service_path = service_path.clone();
        move || {
            let mut listener = SurfaceShareListener::bind(&service_path).expect("bind");
            listening.send(()).expect("the test waits");
            let client = listener.accept_within(SURFACE_SHARE_RESPONSE_TIMEOUT);
            serve(client.expect("accept").expect("a client connects"))
        }
    });
    wait_until_listening.recv().expect("the service listens");
    (
        SurfaceShareConnectionOfThisImporter::new(service_path),
        service,
        socket_directory,
    )
}

fn answer_the_next_request(client: &mut AcceptedSurfaceShareConnection, reply: &serde_json::Value) {
    client
        .next_request()
        .expect("read the request")
        .expect("a request");
    client
        .reply(
            reply.to_string().as_bytes(),
            &[] as &[SurfaceShareTransferredHandle],
        )
        .expect("write the reply");
}

/// A reply listing a retired pool slot drops its import, so no later frame
/// reads the retired slot's memory.
#[test]
fn a_reply_listing_a_retired_pool_slot_drops_its_import() {
    let (connection, service, _socket_directory) = a_connection_to_a_service(|mut client| {
        answer_the_next_request(&mut client, &serde_json::json!({ "ok": true }));
        answer_the_next_request(
            &mut client,
            &serde_json::json!({
                streamlib_surface_client::SURFACE_SHARE_RETIRED_POOL_SLOTS_FIELD: ["slot-a"]
            }),
        );
        client
    });
    let (_, _, reservation) = connection
        .exchange(&serde_json::json!({ "op": "check_out" }), &[], |_| {
            connection
                .pool_slot_imports_by_pool_slot()
                .reserve_for_a_fresh_import("slot-a")
        })
        .expect("the first round trip");
    reservation.set(Arc::new(1)).expect("a fresh reservation");
    assert!(
        connection
            .pool_slot_imports_by_pool_slot()
            .import_held_for("slot-a")
            .is_some()
    );

    connection
        .request(&serde_json::json!({ "op": "check_out" }))
        .expect("the second round trip");

    assert!(
        connection
            .pool_slot_imports_by_pool_slot()
            .import_held_for("slot-a")
            .is_none()
    );
    drop(service.join().expect("service thread"));
}

/// A connection the service closed holds nothing on the service's side, so
/// it is dropped rather than set aside.
#[test]
fn a_connection_the_service_closed_is_dropped_rather_than_set_aside() {
    let (connection, service, _socket_directory) = a_connection_to_a_service(|mut client| {
        client
            .next_request()
            .expect("read the request")
            .expect("a request");
    });

    let refusal = connection
        .request(&serde_json::json!({ "op": "check_out" }))
        .expect_err("a closed connection fails the request");

    assert!(refusal.contains("closed the connection"), "{refusal}");
    assert!(
        connection
            .connections_set_aside_after_a_failure
            .lock()
            .is_empty()
    );
    service.join().expect("service thread");
}
