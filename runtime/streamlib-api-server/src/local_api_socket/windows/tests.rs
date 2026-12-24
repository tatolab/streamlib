// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::control_plane_stub_support::{
    LocalApiServedOnAFreshSocket, LocalApiTestClientStream, connect_to_the_local_api_at,
    end_the_clients_input,
};
use crate::handlers::router_surface_tests::a_control_plane_router_stub_runtime;

const HEALTH_REQUEST: &[u8] = b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n";

fn serve_the_stub_router_on_a_fresh_pipe() -> LocalApiServedOnAFreshSocket {
    LocalApiServedOnAFreshSocket::over(a_control_plane_router_stub_runtime())
}

async fn read_the_health_answer(client: &mut LocalApiTestClientStream) {
    let mut answered = Vec::new();
    while !answered.ends_with(b"\r\n\r\nok") {
        let mut chunk = [0_u8; 256];
        let read = client.read(&mut chunk).await.unwrap();
        assert_ne!(read, 0, "the server closed the connection before answering");
        answered.extend_from_slice(&chunk[..read]);
    }
    assert!(answered.starts_with(b"HTTP/1.1 200 "));
}

#[tokio::test]
async fn clients_connected_together_are_each_answered() {
    let served = serve_the_stub_router_on_a_fresh_pipe();
    let mut clients = Vec::new();
    for _ in 0..20 {
        clients.push(
            connect_to_the_local_api_at(&served.local_api_socket_path)
                .await
                .unwrap(),
        );
    }

    for client in clients.iter_mut().rev() {
        client.write_all(HEALTH_REQUEST).await.unwrap();
        read_the_health_answer(client).await;
    }
}

#[tokio::test]
async fn a_client_that_leaves_before_it_asks_does_not_stop_the_next_one() {
    let served = serve_the_stub_router_on_a_fresh_pipe();
    for _ in 0..20 {
        drop(
            connect_to_the_local_api_at(&served.local_api_socket_path)
                .await
                .unwrap(),
        );
    }

    let mut client = connect_to_the_local_api_at(&served.local_api_socket_path)
        .await
        .unwrap();
    client.write_all(HEALTH_REQUEST).await.unwrap();
    read_the_health_answer(&mut client).await;
}

/// Node.js writes one empty message at the end of an HTTP request.
#[tokio::test]
async fn one_empty_write_leaves_the_connection_open() {
    let served = serve_the_stub_router_on_a_fresh_pipe();
    let mut client = connect_to_the_local_api_at(&served.local_api_socket_path)
        .await
        .unwrap();

    for _ in 0..3 {
        client.write_all(HEALTH_REQUEST).await.unwrap();
        assert_eq!(client.write(&[]).await.unwrap(), 0);
        read_the_health_answer(&mut client).await;
    }
}

#[tokio::test]
async fn a_client_that_ends_its_input_reads_the_end_of_the_answers() {
    let served = serve_the_stub_router_on_a_fresh_pipe();
    let mut client = connect_to_the_local_api_at(&served.local_api_socket_path)
        .await
        .unwrap();
    client.write_all(HEALTH_REQUEST).await.unwrap();
    read_the_health_answer(&mut client).await;
    let (mut answers, mut requests) = tokio::io::split(client);
    end_the_clients_input(&mut requests).await;

    let mut left_to_read = Vec::new();
    // A pipe whose server closed it ends the read with an error on some reads and none on others.
    let _the_pipe_ended = tokio::time::timeout(
        Duration::from_secs(5),
        answers.read_to_end(&mut left_to_read),
    )
    .await
    .expect("the server closes the connection once the client's input ended");

    assert_eq!(left_to_read, b"");
}

#[tokio::test]
async fn a_second_bind_while_the_first_serves_is_refused_naming_the_pipe() {
    let served = serve_the_stub_router_on_a_fresh_pipe();

    let refusal = bind_local_api_socket(&served.local_api_socket_path)
        .unwrap_err()
        .to_string();

    assert!(
        refusal.contains(&served.local_api_socket_path.display().to_string()),
        "{refusal}"
    );
    assert!(
        refusal.contains("another process already serves it"),
        "{refusal}"
    );
}

#[tokio::test]
async fn dropping_the_running_server_closes_its_connections_and_frees_the_pipe() {
    let mut served = serve_the_stub_router_on_a_fresh_pipe();
    let mut held_connection = connect_to_the_local_api_at(&served.local_api_socket_path)
        .await
        .unwrap();
    held_connection.write_all(HEALTH_REQUEST).await.unwrap();
    read_the_health_answer(&mut held_connection).await;

    served.stop_serving();

    let mut after_the_drop = [0_u8; 1];
    let read_after_the_drop = tokio::time::timeout(
        Duration::from_secs(5),
        held_connection.read(&mut after_the_drop),
    )
    .await
    .expect("the server must close a held connection once it is dropped");
    assert!(
        matches!(read_after_the_drop, Ok(0) | Err(_)),
        "the held connection must be closed, not answered: {read_after_the_drop:?}"
    );
    drop(held_connection);
    drop(bind_local_api_socket(&served.local_api_socket_path).unwrap());
}
