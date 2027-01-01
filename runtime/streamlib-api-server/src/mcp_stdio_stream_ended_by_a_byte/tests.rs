// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

#[tokio::test]
async fn the_input_ends_at_the_byte_and_the_output_stays_open() {
    let (mut client, served) = tokio::io::duplex(1024);
    let mut served = McpStdioStreamEndedByAByte::over(served);
    client.write_all(b"{\"id\":1}\n\x04ignored").await.unwrap();

    let mut read = Vec::new();
    served.read_to_end(&mut read).await.unwrap();
    assert_eq!(read, b"{\"id\":1}\n");

    served.write_all(b"answer").await.unwrap();
    let mut answer = [0_u8; 6];
    client.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"answer");
}

#[tokio::test]
async fn the_byte_alone_ends_the_input_and_keeps_what_the_buffer_already_held() {
    let (mut client, served) = tokio::io::duplex(1024);
    let mut served = McpStdioStreamEndedByAByte::over(served);
    client.write_all(b"\x04").await.unwrap();

    let mut storage = [0_u8; 16];
    let mut read_into = ReadBuf::new(&mut storage);
    read_into.put_slice(b"held\x04");
    std::future::poll_fn(|context| Pin::new(&mut served).poll_read(context, &mut read_into))
        .await
        .unwrap();

    assert_eq!(read_into.filled(), b"held\x04");
}

#[tokio::test]
async fn a_client_that_closes_without_the_byte_ends_the_input_too() {
    let (mut client, served) = tokio::io::duplex(1024);
    client.write_all(b"last").await.unwrap();
    drop(client);

    let mut read = Vec::new();
    McpStdioStreamEndedByAByte::over(served)
        .read_to_end(&mut read)
        .await
        .unwrap();

    assert_eq!(read, b"last");
}
