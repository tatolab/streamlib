// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix;
use iceoryx2::prelude::*;
use std::os::fd::AsRawFd;

fn unique_suffix(tag: &str) -> String {
    format!(
        "test/scheduling-loop/{tag}/{}",
        mint_machine_global_unique_name_suffix()
    )
}

fn listener_fd_of(listener: &iceoryx2::port::listener::Listener<ipc_threadsafe::Service>) -> i32 {
    // SAFETY: every caller uses the fd only while `listener` is alive.
    unsafe { listener.file_descriptor().native_handle() }
}

/// A destination that loses its last inbound link drops its listener, and
/// the next connect creates a new one the readiness queue never saw. The runner
/// keeps its waiter on the listener the mailboxes hold now, so a frame on
/// the reconnected link wakes it. Revert lock: register the listener once
/// before the loop and the second notify below wakes nothing.
#[test]
fn the_waiter_follows_a_listener_replaced_after_the_last_link_went_away() {
    let node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
    let open_event_service = |suffix: &str| {
        node.service_builder(&ServiceName::new(&unique_suffix(suffix)).unwrap())
            .event()
            .max_notifiers(1)
            .max_listeners(1)
            .open_or_create()
            .unwrap()
    };
    let mut waiter = None;
    let mut waiter_setup_failed = false;

    let first = open_event_service("replaced-first");
    let first_listener =
        crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&first)
            .unwrap();
    let first_fd = listener_fd_of(&first_listener);
    refresh_reactive_loop_waiter(
        "Preactive",
        &mut waiter,
        &mut waiter_setup_failed,
        ReactiveLoopWaitedFds {
            listener: Some((first_fd, 1)),
            reactive_loop_wake_fd: None,
            control_arrival_fd: None,
        },
    );
    let first_readiness_queue_fd = waiter
        .as_ref()
        .expect("a waiter for the first listener")
        .readiness_queue
        .readiness_queue_fd
        .as_raw_fd();

    refresh_reactive_loop_waiter(
        "Preactive",
        &mut waiter,
        &mut waiter_setup_failed,
        ReactiveLoopWaitedFds {
            listener: Some((first_fd, 1)),
            reactive_loop_wake_fd: None,
            control_arrival_fd: None,
        },
    );
    assert_eq!(
        waiter
            .as_ref()
            .map(|registered| registered.readiness_queue.readiness_queue_fd.as_raw_fd()),
        Some(first_readiness_queue_fd),
        "the same listener keeps the same waiter"
    );

    // The last link goes, and the listener with it.
    drop(first_listener);
    refresh_reactive_loop_waiter(
        "Preactive",
        &mut waiter,
        &mut waiter_setup_failed,
        ReactiveLoopWaitedFds {
            listener: None,
            reactive_loop_wake_fd: None,
            control_arrival_fd: None,
        },
    );
    assert!(
        waiter.is_none(),
        "a waiter on a dropped listener is released"
    );

    // A reconnect creates a new listener, on a fresh notify service.
    let second = open_event_service("replaced-second");
    let second_listener =
        crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&second)
            .unwrap();
    let second_fd = listener_fd_of(&second_listener);
    refresh_reactive_loop_waiter(
        "Preactive",
        &mut waiter,
        &mut waiter_setup_failed,
        ReactiveLoopWaitedFds {
            listener: Some((second_fd, 2)),
            reactive_loop_wake_fd: None,
            control_arrival_fd: None,
        },
    );
    let waiter = waiter.expect("a waiter for the new listener");
    let notifier = second.notifier_builder().create().unwrap();

    notifier.notify().unwrap();
    let outcome = waiter.wait(std::time::Duration::ZERO);
    assert!(
        matches!(outcome, ReactiveLoopWakeOutcome::Notified),
        "a notify on the reconnected link must wake the runner; got {outcome:?}"
    );
    second_listener.try_wait(|_| {}).unwrap();
}
