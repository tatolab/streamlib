// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Requests a test sends a stub's local API over its socket.

/// Send `request_head` over `stream` and read the response head back, byte by
/// byte so nothing an upgraded protocol streams after it is consumed.
pub(crate) async fn response_head_over_the_socket(
    stream: &mut super::LocalApiTestClientStream,
    request_head: &str,
) -> String {
    use ::tokio::io::{AsyncReadExt, AsyncWriteExt};

    stream.write_all(request_head.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    String::from_utf8(head).unwrap()
}

/// One HTTP/1.1 POST of `request_body` over the socket at
/// `local_api_socket_path`: its status line and body.
#[cfg(feature = "machine-directories-under-a-test-root")]
pub(crate) async fn http_post_over_the_local_api_socket(
    local_api_socket_path: &std::path::Path,
    request_target: &str,
    request_body: &str,
) -> (String, String) {
    let mut connection = super::connect_to_the_local_api_at(local_api_socket_path)
        .await
        .expect("the local API socket accepts a connection");
    ::tokio::io::AsyncWriteExt::write_all(
        &mut connection,
        format!(
            "POST {request_target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
             Content-Length: {}\r\n\r\n{request_body}",
            request_body.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut answer = Vec::new();
    ::tokio::io::AsyncReadExt::read_to_end(&mut connection, &mut answer)
        .await
        .unwrap();
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let (head, body) = answer
        .split_once("\r\n\r\n")
        .expect("a complete response head");
    (
        head.lines().next().unwrap_or_default().to_string(),
        body.to_string(),
    )
}
