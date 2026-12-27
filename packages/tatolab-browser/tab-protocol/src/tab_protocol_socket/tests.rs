// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::tab_connection::a_pair_of_tab_connections;
use crate::{TabProtocolMessageFromBrowserHost, TabProtocolMessageFromNode};
#[cfg(unix)]
use std::io::{Read, Seek};
#[cfg(unix)]
use std::os::fd::AsRawFd;

#[test]
fn a_send_the_peer_never_reads_fails_by_its_deadline() {
    let (node_end, _host_end_that_never_reads) = a_pair_of_tab_connections().unwrap();
    let mut writer =
        TabProtocolMessageWriter::over(node_end).sending_within(Duration::from_millis(200));
    let message_larger_than_the_socket_buffer = TabProtocolMessageFromBrowserHost::TabLog {
        level: crate::BrowserHostTabLogLevel::Info,
        message: "x".repeat(8 * 1024 * 1024),
    };

    let started = Instant::now();
    let sent = writer.send(&message_larger_than_the_socket_buffer, &[]);

    assert!(sent.is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn messages_cross_in_order() {
    let (node_end, host_end) = a_pair_of_tab_connections().unwrap();
    let mut writer = TabProtocolMessageWriter::over(node_end);
    let mut reader = TabProtocolMessageReader::over(host_end);
    for slot in 0..100 {
        writer
            .send(&TabProtocolMessageFromNode::ReleaseFrameSlot { slot }, &[])
            .unwrap();
    }
    for slot in 0..100 {
        assert_eq!(
            reader.receive::<TabProtocolMessageFromNode>().unwrap(),
            TabProtocolMessageFromNode::ReleaseFrameSlot { slot }
        );
    }
}

#[cfg(unix)]
#[test]
fn a_descriptor_arrives_with_the_message_that_carries_it() {
    let (host_end, node_end) = a_pair_of_tab_connections().unwrap();
    let mut writer = TabProtocolMessageWriter::over(host_end);
    let mut reader = TabProtocolMessageReader::over(node_end);
    let mut shared_file = tempfile_with(b"painted");
    writer
        .send(
            &TabProtocolMessageFromBrowserHost::TabOpened {
                tab_protocol_version: 1,
                browser_host_process_id: 9,
                paints_into_shared_textures: true,
                frame_slots_shared_memory_name: None,
            },
            &[shared_file.as_raw_fd()],
        )
        .unwrap();
    let message: TabProtocolMessageFromBrowserHost = reader.receive().unwrap();
    assert_eq!(message.attached_descriptor_count(), 1);
    let received = std::fs::File::from(reader.take_attached_descriptor().unwrap());
    let mut received = received;
    received.rewind().unwrap();
    let mut contents = String::new();
    received.read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "painted");
    shared_file.rewind().unwrap();
    assert!(reader.take_attached_descriptor().is_err());
}

#[test]
fn a_closed_peer_reads_as_the_end() {
    let (node_end, host_end) = a_pair_of_tab_connections().unwrap();
    drop(node_end);
    let mut reader = TabProtocolMessageReader::over(host_end);
    assert!(matches!(
        reader.receive::<TabProtocolMessageFromNode>(),
        Err(TabProtocolSocketFailure::Ended)
    ));
}

#[test]
fn a_length_past_the_bound_is_refused() {
    let (mut node_end, host_end) = a_pair_of_tab_connections().unwrap();
    node_end
        .write_all(&((MOST_TAB_PROTOCOL_MESSAGE_BYTES as u32) + 1).to_le_bytes())
        .unwrap();
    let mut reader = TabProtocolMessageReader::over(host_end);
    assert!(matches!(
        reader.receive::<TabProtocolMessageFromNode>(),
        Err(TabProtocolSocketFailure::Encoding(_))
    ));
}

#[test]
fn a_message_trickled_a_byte_at_a_time_fails_by_one_deadline() {
    let (mut node_end, host_end) = a_pair_of_tab_connections().unwrap();
    let trickling = std::thread::spawn(move || {
        if node_end.write_all(&64u32.to_le_bytes()).is_err() {
            return;
        }
        for _ in 0..40 {
            if node_end.write_all(&[0]).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let mut reader = TabProtocolMessageReader::over(host_end);

    let started = Instant::now();
    let received = reader.receive_within::<TabProtocolMessageFromNode>(Duration::from_millis(300));

    assert!(
        matches!(
            &received,
            Err(TabProtocolSocketFailure::Io(failure))
                if matches!(
                    failure.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                )
        ),
        "{received:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(reader);
    trickling.join().unwrap();
}

#[test]
fn after_a_bounded_receive_the_next_receive_waits_without_bound() {
    let (host_end, node_end) = a_pair_of_tab_connections().unwrap();
    let mut reader = TabProtocolMessageReader::over(host_end);
    let mut writer = TabProtocolMessageWriter::over(node_end);
    writer
        .send(&TabProtocolMessageFromNode::CloseTab, &[])
        .unwrap();
    reader
        .receive_within::<TabProtocolMessageFromNode>(Duration::from_millis(50))
        .unwrap();
    let late_sender = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        writer
            .send(&TabProtocolMessageFromNode::CloseTab, &[])
            .unwrap();
    });

    let received = reader.receive::<TabProtocolMessageFromNode>();

    assert!(
        matches!(received, Ok(TabProtocolMessageFromNode::CloseTab)),
        "{received:?}"
    );
    late_sender.join().unwrap();
}

#[cfg(unix)]
#[test]
fn descriptors_no_message_takes_are_discarded() {
    let (host_end, node_end) = a_pair_of_tab_connections().unwrap();
    let mut writer = TabProtocolMessageWriter::over(node_end);
    let mut reader = TabProtocolMessageReader::over(host_end);
    let unrequested_file = tempfile_with(b"unrequested");
    writer
        .send(
            &TabProtocolMessageFromNode::ReleaseFrameSlot { slot: 0 },
            &[unrequested_file.as_raw_fd()],
        )
        .unwrap();
    reader.receive::<TabProtocolMessageFromNode>().unwrap();

    reader.discard_attached_descriptors();

    assert!(reader.take_attached_descriptor().is_err());
}

#[cfg(unix)]
fn tempfile_with(contents: &[u8]) -> std::fs::File {
    let path = std::env::temp_dir().join(format!(
        "tab-protocol-descriptor-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    file.write_all(contents).unwrap();
    file
}
