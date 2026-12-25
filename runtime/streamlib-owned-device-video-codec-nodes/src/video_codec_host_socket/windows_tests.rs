// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::{Read as _, Write as _};
use std::os::windows::io::{AsHandle as _, OwnedHandle};

use streamlib_runtime_client_contract::windows_named_pipe_stream::a_pipe_path_no_other_process_guesses;

use super::{
    VideoCodecHostListener, VideoCodecHostSocket, connect_to_the_video_codec_host,
    read_a_length_prefix_and_the_handles_with_it, write_a_message_with_handles,
};

const MESSAGE: &[u8] = &[3, 0, 0, 0, b'a', b'b', b'c'];

/// Both ends, the host's having sent [`MESSAGE`] with `handle_count` handles.
fn a_message_sent_with(handle_count: usize) -> (VideoCodecHostSocket, VideoCodecHostSocket) {
    let (mut host_end, node_end) = VideoCodecHostSocket::pair().unwrap();
    let files: Vec<OwnedHandle> = (0..handle_count)
        .map(|_| tempfile::tempfile().unwrap().into())
        .collect();
    let lent: Vec<_> = files.iter().map(|file| file.as_handle()).collect();
    write_a_message_with_handles(&mut host_end, MESSAGE, &lent).unwrap();
    (host_end, node_end)
}

#[test]
fn the_length_a_message_with_handles_announces_is_its_own() {
    let (_host_end, mut node_end) = a_message_sent_with(2);
    let (length_prefix, handles) = read_a_length_prefix_and_the_handles_with_it(&mut node_end, 2)
        .unwrap()
        .unwrap();
    assert_eq!(u32::from_le_bytes(length_prefix), 3);
    let mut announced = [0u8; 3];
    node_end.read_exact(&mut announced).unwrap();
    assert_eq!(&announced, b"abc");
    assert_eq!(handles.owned_once_the_message_is_read().len(), 2);
}

/// A host that ended is replaced at the same endpoint while a node still has its end open, as an
/// idle one does.
#[test]
fn a_host_started_again_listens_beside_a_node_the_ended_one_left_connected() {
    let endpoint = a_pipe_path_no_other_process_guesses("tatolab-video-codec-host-test");
    let mut ended_host = VideoCodecHostListener::bind(&endpoint).unwrap();
    let node_left_connected = connect_to_the_video_codec_host(&endpoint).unwrap();
    drop(ended_host.accept().unwrap());
    drop(ended_host);

    let mut host = VideoCodecHostListener::bind(&endpoint).unwrap();
    let mut node = connect_to_the_video_codec_host(&endpoint).unwrap();
    node.write_all(b"hi").unwrap();
    let mut heard = [0u8; 2];
    host.accept().unwrap().read_exact(&mut heard).unwrap();

    assert_eq!(&heard, b"hi");
    drop(node_left_connected);
}

#[test]
fn a_message_with_more_handles_than_asked_for_is_refused_naming_both_counts() {
    let (_host_end, mut node_end) = a_message_sent_with(3);
    let refusal = read_a_length_prefix_and_the_handles_with_it(&mut node_end, 2)
        .err()
        .expect("too many handles are refused")
        .to_string();
    assert!(refusal.contains('3') && refusal.contains('2'), "{refusal}");
}

/// A node's connection reaches a listener bound and accepting on one thread.
#[test]
fn a_listener_takes_one_node_after_another() {
    let endpoint = a_pipe_path_no_other_process_guesses("tatolab-video-codec-host-test");
    let bound_at = endpoint.clone();
    let (bound, is_bound) = std::sync::mpsc::channel();
    let host = std::thread::spawn(move || {
        let mut listener = VideoCodecHostListener::bind(&bound_at).unwrap();
        bound.send(()).unwrap();
        for _ in 0..2 {
            let mut node = listener.accept().unwrap();
            let mut said = [0u8; 2];
            node.read_exact(&mut said).unwrap();
            node.write_all(&said).unwrap();
        }
    });
    is_bound.recv().unwrap();
    for said in [*b"hi", *b"yo"] {
        let mut node = connect_to_the_video_codec_host(&endpoint).unwrap();
        node.write_all(&said).unwrap();
        let mut heard = [0u8; 2];
        node.read_exact(&mut heard).unwrap();
        assert_eq!(heard, said);
    }
    host.join().unwrap();
}
