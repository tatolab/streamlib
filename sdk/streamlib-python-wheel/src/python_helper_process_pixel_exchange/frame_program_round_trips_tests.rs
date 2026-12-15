// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::mpsc;
use std::time::Duration;

use streamlib::sdk::iceoryx2::{FrameProgramChannelServiceNames, Iceoryx2Node};

use super::*;

/// Longest the test waits on a Python thread.
const LONGEST_A_THREAD_IS_WAITED_ON: Duration = Duration::from_secs(5);

/// Two Python threads asking for the channel while it is being opened
/// wait for it with the GIL let go, so each attaches in turn, and both are
/// answered the one channel once it opened.
#[test]
fn two_first_declarations_on_two_python_threads_wait_for_the_channel_with_the_gil_let_go() {
    let service_names =
        FrameProgramChannelServiceNames::of_a_new_channel_of("wheel-frame-program-channel-test");
    let _engine = Iceoryx2Node::for_this_test_process()
        .create_frame_program_channel_of_the_engine(service_names.clone())
        .expect("the stand-in engine creates the channel");
    Python::initialize();
    let exchange_client = Python::attach(|python| {
        Arc::new(HelperProcessGpuExchangeClient::new(
            python.None(),
            python.None(),
            "/nonexistent/surface-share-of-a-channel-test",
            Ok([0; 16]),
            "helper:frame-program-channel-test".to_string(),
        ))
    });
    exchange_client.note_the_iceoryx2_node_of_this_helper(Iceoryx2Node::for_this_test_process());

    let channel_being_opened = exchange_client.frame_program_channel.lock();
    let (attached_tx, attached) = mpsc::channel();
    let (answered_tx, answered) = mpsc::channel();
    for _ in 0..2 {
        let exchange_client = Arc::clone(&exchange_client);
        let service_names = service_names.clone();
        let attached_tx = attached_tx.clone();
        let answered_tx = answered_tx.clone();
        std::thread::spawn(move || {
            Python::attach(|python| {
                let _ = attached_tx.send(());
                let _ = answered_tx
                    .send(exchange_client.frame_program_channel_named(python, service_names));
            });
        });
    }
    let both_attached =
        (0..2).all(|_| attached.recv_timeout(LONGEST_A_THREAD_IS_WAITED_ON).is_ok());
    drop(channel_being_opened);
    assert!(
        both_attached,
        "a thread waiting for the channel holds the GIL, so the other never attached"
    );

    let channels: Vec<_> = (0..2)
        .map(|_| {
            answered
                .recv_timeout(LONGEST_A_THREAD_IS_WAITED_ON)
                .expect("each thread is answered")
                .expect("the channel opens")
        })
        .collect();
    assert!(
        Arc::ptr_eq(&channels[0], &channels[1]),
        "both are answered the one channel"
    );
}
