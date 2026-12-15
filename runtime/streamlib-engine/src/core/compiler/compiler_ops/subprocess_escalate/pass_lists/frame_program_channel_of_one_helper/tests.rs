// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::mpsc;
use std::time::Duration;

use super::*;

#[test]
fn a_helper_opened_no_channel_names_none() {
    assert_eq!(
        FrameProgramChannelOfOneHelper::default()
            .service_names_created_at_the_first_retained_declaration()
            .expect("nothing to create"),
        None
    );
}

#[test]
fn the_channel_is_created_once_and_its_worker_started_with_its_engine_side() {
    let (engine_side_tx, engine_side_rx) = mpsc::channel();
    let channel = FrameProgramChannelOfOneHelper::default();
    channel.create_at_the_first_retained_declaration(
        Iceoryx2Node::for_this_test_process(),
        "frame-program-channel-test".to_string(),
        Box::new(move |engine_side| {
            engine_side_tx
                .send(engine_side)
                .map_err(|_| Error::Runtime("the test stopped listening".to_string()))
        }),
    );

    let first = channel
        .service_names_created_at_the_first_retained_declaration()
        .expect("the channel is created")
        .expect("a helper opened a channel names it");
    let second = channel
        .service_names_created_at_the_first_retained_declaration()
        .expect("the channel is named again")
        .expect("a helper opened a channel names it");

    assert_eq!(first, second, "a later declaration names the same channel");
    let handed = engine_side_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the worker is started with the engine side");
    assert_eq!(handed.service_names(), &first);
    assert!(
        engine_side_rx.try_recv().is_err(),
        "the channel is created once"
    );
}

#[test]
fn a_channel_whose_worker_cannot_start_is_refused_at_every_declaration_after_for_the_same_reason() {
    let channel = FrameProgramChannelOfOneHelper::default();
    channel.create_at_the_first_retained_declaration(
        Iceoryx2Node::for_this_test_process(),
        "frame-program-channel-test".to_string(),
        Box::new(|_engine_side| Err(Error::Runtime("no thread".to_string()))),
    );

    let refusal = channel
        .service_names_created_at_the_first_retained_declaration()
        .expect_err("the worker cannot start");

    assert!(
        refusal.to_string().contains("frame program worker"),
        "{refusal}"
    );
    let refused_again = channel
        .service_names_created_at_the_first_retained_declaration()
        .expect_err("a later declaration is refused too");
    assert_eq!(
        refused_again.to_string(),
        refusal.to_string(),
        "a later declaration is refused for the first refusal's reason"
    );
}
