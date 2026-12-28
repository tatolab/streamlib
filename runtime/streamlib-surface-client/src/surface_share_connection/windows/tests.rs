// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::PipeReader;

use streamlib_runtime_client_contract::windows_named_pipe_stream::a_pipe_path_no_other_process_guesses;

use super::*;

const LONG_ENOUGH_FOR_A_LOCAL_CLIENT: Duration = Duration::from_secs(10);

/// Serve one client with `serve`, and hand its connection back.
fn a_client_served_by<Served: Send + 'static>(
    serve: impl FnOnce(AcceptedSurfaceShareConnection) -> Served + Send + 'static,
) -> (SurfaceShareConnection, std::thread::JoinHandle<Served>) {
    let path = a_pipe_path_no_other_process_guesses("tatolab-surface-share-windows-test");
    let (listening, wait_until_listening) = std::sync::mpsc::channel();
    let service = std::thread::spawn({
        let path = path.clone();
        move || {
            let mut listener = SurfaceShareListener::bind(&path).unwrap();
            listening.send(()).unwrap();
            let client = listener.accept_within(LONG_ENOUGH_FOR_A_LOCAL_CLIENT);
            serve(client.unwrap().expect("a client connects"))
        }
    });
    wait_until_listening.recv().unwrap();
    (connect_to_surface_share(&path).unwrap(), service)
}

/// Whether every handle to the other end of `reader` is closed, read without waiting for one that
/// is not.
fn every_writer_is_closed(mut reader: PipeReader) -> bool {
    let (read, wait_for_the_read) = std::sync::mpsc::channel();
    std::thread::spawn(move || read.send(reader.read(&mut [0u8; 1])));
    matches!(
        wait_for_the_read.recv_timeout(Duration::from_secs(1)),
        Ok(Ok(0))
    )
}

#[test]
fn a_request_to_a_service_that_has_gone_closes_the_handles_it_would_have_sent() {
    let (connection, service) = a_client_served_by(drop);
    service.join().unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    let writer = OwnedHandle::from(writer);

    let refused = send_request_with_handles(
        &connection,
        &serde_json::json!({}),
        &[lend_a_surface_share_handle(&writer)],
        0,
    );
    drop(writer);

    assert!(refused.is_err());
    assert!(every_writer_is_closed(reader));
}

#[test]
fn a_request_the_service_may_yet_read_keeps_its_handles_open() {
    let (stop, wait_until_stopped) = std::sync::mpsc::channel::<()>();
    let (connection, service) = a_client_served_by(move |client| {
        let _ = wait_until_stopped.recv();
        drop(client);
    });
    connection
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    let writer = OwnedHandle::from(writer);

    let unanswered = send_request_with_handles(
        &connection,
        &serde_json::json!({}),
        &[lend_a_surface_share_handle(&writer)],
        0,
    );
    drop(writer);

    assert_eq!(unanswered.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
    assert!(!every_writer_is_closed(reader));
    drop(stop);
    service.join().unwrap();
}

#[test]
fn a_value_that_names_no_handle_to_share_is_refused_by_name_and_the_next_request_read() {
    let (connection, service) = a_client_served_by(|mut client| {
        let request = client.next_request().unwrap().expect("the request after");
        client.reply(b"{}", &[] as &[OwnedHandle]).unwrap();
        request.json
    });
    let mut stream = connection.try_clone().unwrap();

    for (value, named) in [(-1, "pseudo-handle"), (-2, "pseudo-handle"), (0, "opened")] {
        stream
            .write_all(&message_bytes(
                b"{}",
                &[HandleValueInTheClient::from_bits(i64::cast_unsigned(value))],
            ))
            .unwrap();
        let refusal = read_a_message(&mut stream, 0).unwrap().expect("a refusal");
        let refusal = String::from_utf8(refusal.json).unwrap();
        assert!(refusal.contains(named), "{value}: {refusal}");
    }
    send_request_with_handles(&connection, &serde_json::json!({"op": "next"}), &[], 0).unwrap();

    assert_eq!(service.join().unwrap(), br#"{"op":"next"}"#);
}
