// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::fs::File;
use std::io::{Read as _, Seek as _, Write as _};
#[cfg(target_os = "linux")]
use std::os::fd::AsFd as _;
#[cfg(windows)]
use std::os::windows::io::AsHandle as _;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use super::*;

const LONG_ENOUGH_FOR_A_LOCAL_CLIENT: Duration = Duration::from_secs(10);

#[cfg(target_os = "linux")]
fn a_service_path(folder: &tempfile::TempDir) -> PathBuf {
    folder.path().join("surface-share.sock")
}

#[cfg(windows)]
fn a_service_path(_folder: &tempfile::TempDir) -> PathBuf {
    streamlib_runtime_client_contract::windows_named_pipe_stream::a_pipe_path_no_other_process_guesses(
        "tatolab-surface-share-test",
    )
}

fn lent(file: &File) -> BorrowedSurfaceShareHandle<'_> {
    #[cfg(target_os = "linux")]
    return file.as_fd();
    #[cfg(windows)]
    return file.as_handle();
}

fn a_file_holding(contents: &str) -> File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(contents.as_bytes()).unwrap();
    file
}

fn contents_of(handle: OwnedSurfaceShareHandle) -> String {
    let mut file = File::from(handle);
    file.rewind().unwrap();
    let mut contents = String::new();
    file.read_to_string(&mut contents).unwrap();
    contents
}

/// Serve `connection_count` connections at `path` on a thread of its own, each with `serve`, once
/// the path is listened at.
fn a_service_at<Served: Send + 'static>(
    path: &Path,
    connection_count: usize,
    serve: impl Fn(AcceptedSurfaceShareConnection) -> Served + Send + 'static,
) -> JoinHandle<Vec<Served>> {
    let (listening, wait_until_listening) = std::sync::mpsc::channel();
    let path = path.to_path_buf();
    let service = std::thread::spawn(move || {
        let mut listener = SurfaceShareListener::bind(&path).unwrap();
        listening.send(()).unwrap();
        (0..connection_count)
            .map(|_| {
                serve(
                    listener
                        .accept_within(LONG_ENOUGH_FOR_A_LOCAL_CLIENT)
                        .unwrap()
                        .expect("a client connects"),
                )
            })
            .collect()
    });
    wait_until_listening.recv().unwrap();
    service
}

#[test]
fn a_request_and_its_reply_each_carry_handles_in_the_order_they_were_sent() {
    let folder = tempfile::tempdir().unwrap();
    let path = a_service_path(&folder);
    let service = a_service_at(&path, 1, |mut client| {
        assert_eq!(client.client_process_id(), Some(std::process::id()));
        let request = client.next_request().unwrap().expect("a request");
        client
            .reply(
                br#"{"answer":"here"}"#,
                &["third", "fourth"]
                    .map(|contents| OwnedSurfaceShareHandle::from(a_file_holding(contents))),
            )
            .unwrap();
        assert!(client.next_request().unwrap().is_none());
        (
            String::from_utf8(request.json).unwrap(),
            request
                .handles
                .into_iter()
                .map(contents_of)
                .collect::<Vec<_>>(),
        )
    });
    let first = a_file_holding("first");
    let second = a_file_holding("second");
    let connection = connect_to_surface_share(&path).unwrap();

    let (reply, reply_handles) = send_request_with_handles(
        &connection,
        &serde_json::json!({"op": "swap"}),
        &[lent(&first), lent(&second)],
        MAX_SURFACE_SHARE_HANDLES,
    )
    .unwrap();
    drop(connection);

    assert_eq!(reply, serde_json::json!({"answer": "here"}));
    let read_here: Vec<_> = reply_handles.into_iter().map(contents_of).collect();
    assert_eq!(read_here, ["third", "fourth"]);
    let served = service.join().unwrap();
    assert_eq!(
        served,
        [(
            r#"{"op":"swap"}"#.to_string(),
            vec!["first".to_string(), "second".to_string()]
        )]
    );
}

#[test]
fn a_request_past_the_most_handles_is_refused_before_it_is_sent() {
    let folder = tempfile::tempdir().unwrap();
    let path = a_service_path(&folder);
    let service = a_service_at(&path, 1, |mut client| {
        client.next_request().unwrap().is_none()
    });
    let file = a_file_holding("one too many");
    let connection = connect_to_surface_share(&path).unwrap();

    let refused = send_request_with_handles(
        &connection,
        &serde_json::json!({"op": "swap"}),
        &[lent(&file); MAX_SURFACE_SHARE_HANDLES + 1],
        0,
    )
    .unwrap_err();
    drop(connection);

    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(service.join().unwrap(), [true]);
}

#[test]
fn a_service_that_closes_without_a_reply_ends_the_request() {
    let folder = tempfile::tempdir().unwrap();
    let path = a_service_path(&folder);
    let service = a_service_at(&path, 1, |mut client| {
        client.next_request().unwrap().is_some()
    });
    let connection = connect_to_surface_share(&path).unwrap();

    let ended = send_request_with_handles(&connection, &serde_json::json!({}), &[], 0).unwrap_err();

    assert_eq!(ended.kind(), std::io::ErrorKind::UnexpectedEof);
    assert_eq!(service.join().unwrap(), [true]);
}

#[test]
fn a_client_that_left_before_its_reply_leaves_its_requests_to_be_read() {
    let folder = tempfile::tempdir().unwrap();
    let path = a_service_path(&folder);
    let (left, wait_until_it_left) = std::sync::mpsc::channel();
    let wait_until_it_left = std::sync::Mutex::new(wait_until_it_left);
    let service = a_service_at(&path, 1, move |mut client| {
        wait_until_it_left.lock().unwrap().recv().unwrap();
        let request = client.next_request().unwrap().expect("what it sent");
        let refused = client.reply(
            b"{}",
            &[OwnedSurfaceShareHandle::from(a_file_holding("never read"))],
        );
        client.answer_nothing_more();
        (
            request.json.len(),
            refused.is_err(),
            client.next_request().unwrap().is_none(),
        )
    });
    let connection = connect_to_surface_share(&path).unwrap();
    connection
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();

    let unanswered = send_request_with_handles(&connection, &serde_json::json!({}), &[], 0);
    drop(connection);
    left.send(()).unwrap();

    assert!(unanswered.is_err());
    assert_eq!(service.join().unwrap(), [("{}".len(), true, true)]);
}

#[test]
fn clients_connect_one_after_another_and_a_listener_no_one_reaches_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let path = a_service_path(&folder);
    let service = a_service_at(&path, 3, |mut client| {
        client.next_request().unwrap().expect("a request");
        client
            .reply(b"{}", &[] as &[OwnedSurfaceShareHandle])
            .unwrap();
        client
    });

    let connections: Vec<_> = (0..3)
        .map(|_| {
            let connection = connect_to_surface_share(&path).unwrap();
            send_request_with_handles(&connection, &serde_json::json!({}), &[], 0).unwrap();
            connection
        })
        .collect();

    assert_eq!(service.join().unwrap().len(), connections.len());
    let quiet = tempfile::tempdir().unwrap();
    let mut listener = SurfaceShareListener::bind(&a_service_path(&quiet)).unwrap();
    assert!(
        listener
            .accept_within(Duration::from_millis(20))
            .unwrap()
            .is_none()
    );
}
