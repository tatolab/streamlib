// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::mpsc;
use std::time::{Duration, Instant};

use iceoryx2::service::static_config::message_type_details::TypeVariant;

use super::super::HELPER_PROCESSES_A_PROJECT_MAY_HOLD;
use super::*;
use crate::iceoryx2::posix_shared_memory_headroom::POSIX_SHARED_MEMORY_FREE_BYTES_A_RUNTIME_WANTS;
use crate::iceoryx2::{
    FrameProgramDeltaImportedSlot, FrameProgramPassEnableBits, FrameProgramTickOutcome,
    FrameProgramTickRefusal,
};

/// Longest a test waits on the other side of the channel.
const LONGEST_A_SIDE_WAITS: Duration = Duration::from_secs(5);

/// A channel created by an engine's node and opened by a helper's, each in
/// this test process's domain.
fn a_channel_of_the_engine_and_its_helper() -> (
    FrameProgramChannelOfTheEngine,
    FrameProgramChannelOfTheHelper,
) {
    let service_names = FrameProgramChannelServiceNames::of_a_new_channel_of("frame-program-test");
    let engine = Iceoryx2Node::for_this_test_process()
        .create_frame_program_channel_of_the_engine(service_names.clone())
        .expect("the engine creates the channel");
    let helper = Iceoryx2Node::for_this_test_process()
        .open_frame_program_channel_of_the_helper(service_names)
        .expect("the helper opens the channel its engine named");
    (engine, helper)
}

/// Every field of a delta set to something its zeroed delta does not hold.
fn fill_every_field(delta: &mut FrameProgramDelta) {
    delta.program_id = 0x0102_0304_0506_0708;
    delta.epoch = 9;
    delta.layout_version = 1;
    delta.tick = 77;
    delta.frame_number = 31;
    delta.extent = [1920, 1080];
    delta.arena_bytes_used = 48;
    delta.name_the_beat_tick(Some(-3));
    delta.pass_enabled = FrameProgramPassEnableBits::from_words([0b1011, 1 << 63]);
    delta.history_reset = 0b10;
    delta.imported[3] = FrameProgramDeltaImportedSlot {
        pool: [0xAB; 16],
        slot: 5,
        ready_or_previous: 0,
        generation: 11,
    };
    for (place, byte) in delta.arena.iter_mut().enumerate() {
        *byte = (place % 251) as u8;
    }
    let last = delta.arena.len() - 1;
    delta.arena[last] = 0xEE;
}

/// An answer to `delta` naming a value in every field, as the engine would
/// write one.
fn an_answer_to(delta: &FrameProgramDelta) -> FrameProgramTickAnswered {
    let mut answer = FrameProgramTickAnswered::of(
        delta.program_id,
        delta.epoch,
        delta.tick,
        FrameProgramTickOutcome::Refused,
    )
    .refusing(FrameProgramTickRefusal::RunRefused, Some(2), Some(4));
    answer.current_epoch = delta.epoch + 1;
    answer.batch_number = 1234;
    answer.gpu_times_count = 1;
    answer.gpu_times[0].tick = delta.tick.wrapping_sub(1);
    answer.gpu_times[0].gpu_ns = 999;
    answer
}

/// Answer, on another thread, each delta the engine's side receives within
/// [`LONGEST_A_SIDE_WAITS`], handing each delta to the test.
fn answer_on_another_thread(
    engine: FrameProgramChannelOfTheEngine,
    deltas_to_answer: usize,
) -> (
    mpsc::Receiver<FrameProgramDelta>,
    std::thread::JoinHandle<()>,
) {
    let (deltas_received_tx, deltas_received) = mpsc::channel();
    let engine_side = std::thread::spawn(move || {
        let deadline = Instant::now() + LONGEST_A_SIDE_WAITS;
        let mut answered = 0;
        while answered < deltas_to_answer && Instant::now() < deadline {
            engine
                .wait_for_a_delta_within(Duration::from_millis(50))
                .expect("the engine waits on its listener");
            answered += engine
                .answer_each_delta_received(|delta, _| {
                    let _ = deltas_received_tx.send(*delta);
                    Some(an_answer_to(delta))
                })
                .expect("the engine answers each delta");
        }
    });
    (deltas_received, engine_side)
}

/// Wait, within [`LONGEST_A_SIDE_WAITS`], until a delta waits on `engine`'s
/// side. A wake may come with none: Windows can deliver the datagram of a
/// notification after the wait that already took what it announced.
fn wait_until_a_delta_waits_on(engine: &FrameProgramChannelOfTheEngine) {
    let deadline = Instant::now() + LONGEST_A_SIDE_WAITS;
    while !engine.a_delta_waits() && Instant::now() < deadline {
        engine
            .wait_for_a_delta_within(Duration::from_millis(50))
            .expect("the engine waits on its listener");
    }
}

#[test]
fn a_delta_reaches_the_engine_whole_and_its_answer_comes_back_whole() {
    let (engine, helper) = a_channel_of_the_engine_and_its_helper();
    let (deltas_received, _engine_side) = answer_on_another_thread(engine, 1);

    let answer = helper
        .send_a_delta_and_wait_for_its_answer(fill_every_field, LONGEST_A_SIDE_WAITS)
        .expect("the engine answers the delta");

    let mut sent = FrameProgramDelta::zeroed();
    fill_every_field(&mut sent);
    let received = deltas_received
        .recv_timeout(LONGEST_A_SIDE_WAITS)
        .expect("the engine received the delta");
    assert_eq!(received, sent, "every byte of the delta crossed");
    assert_eq!(
        answer,
        an_answer_to(&sent),
        "every byte of the answer crossed"
    );
}

#[test]
fn the_engine_takes_as_many_deltas_as_its_node_has_frames_in_flight_and_one_more() {
    let (engine, helper) = a_channel_of_the_engine_and_its_helper();
    let frames_in_flight_and_one_more = MOST_GRAPHICS_FRAMES_A_NODE_MAY_HAVE_IN_FLIGHT as u64 + 1;
    for tick in 0..frames_in_flight_and_one_more {
        let unanswered = helper.send_a_delta_and_wait_for_its_answer(
            |delta| {
                delta.program_id = 1;
                delta.tick = tick;
            },
            Duration::ZERO,
        );
        assert!(
            unanswered.is_err(),
            "nothing answers before the engine takes its deltas"
        );
    }

    engine
        .wait_for_a_delta_within(LONGEST_A_SIDE_WAITS)
        .expect("the engine waits on its listener");
    let mut ticks_taken = Vec::new();
    let answered = engine
        .answer_each_delta_received(|delta, _| {
            ticks_taken.push(delta.tick);
            Some(an_answer_to(delta))
        })
        .expect("the engine answers each delta");

    assert_eq!(answered as u64, frames_in_flight_and_one_more);
    assert_eq!(
        ticks_taken,
        (0..frames_in_flight_and_one_more).collect::<Vec<_>>(),
        "every delta sent before the engine read one is taken, in order"
    );
}

/// A tick answered before the engine is done with its delta has its helper
/// send the next while the engine still holds the first, which a wake that
/// brings no delta leaves holding it.
#[test]
fn a_delta_sent_while_the_engine_holds_one_it_answered_is_taken_after_it() {
    let (engine, helper) = a_channel_of_the_engine_and_its_helper();
    let wake_without_a_delta = engine
        .a_wake_of_its_worker()
        .expect("the engine makes a wake of its own side");
    let engine_side = std::thread::spawn(move || {
        engine
            .wait_for_a_delta_within(LONGEST_A_SIDE_WAITS)
            .expect("the engine waits on its listener");
        let mut ticks_taken = Vec::new();
        engine
            .answer_each_delta_received(|delta, answer_at_once| {
                if delta.tick == 1 {
                    wake_without_a_delta.wake();
                    answer_at_once(an_answer_to(delta));
                    wait_until_a_delta_waits_on(&engine);
                }
                ticks_taken.push(delta.tick);
                Some(an_answer_to(delta))
            })
            .expect("the engine answers each delta");
        (engine, ticks_taken)
    });

    for tick in [1, 2] {
        let answer = helper
            .send_a_delta_and_wait_for_its_answer(|delta| delta.tick = tick, LONGEST_A_SIDE_WAITS)
            .expect("the engine answers the delta");
        assert_eq!(answer.tick, tick);
    }

    let (_engine, ticks_taken) = engine_side.join().expect("the engine's side ends");
    assert_eq!(ticks_taken, [1, 2], "the held delta stays what was sent");
}

#[test]
fn a_helper_waiting_on_its_tick_passes_over_the_answer_to_one_whose_wait_ran_out() {
    let (engine, helper) = a_channel_of_the_engine_and_its_helper();
    assert!(
        helper
            .send_a_delta_and_wait_for_its_answer(|delta| delta.tick = 1, Duration::ZERO)
            .is_err(),
        "the first tick's wait runs out before the engine answers"
    );
    let (_deltas_received, _engine_side) = answer_on_another_thread(engine, 2);

    let answer = helper
        .send_a_delta_and_wait_for_its_answer(|delta| delta.tick = 2, LONGEST_A_SIDE_WAITS)
        .expect("the engine answers the second tick");

    assert_eq!(
        answer.tick, 2,
        "the first tick's late answer is passed over"
    );
}

#[test]
fn a_helper_whose_engine_never_answers_is_refused_once_its_wait_runs_out() {
    let (_engine, helper) = a_channel_of_the_engine_and_its_helper();
    let started = Instant::now();

    let refusal = helper
        .send_a_delta_and_wait_for_its_answer(|delta| delta.tick = 7, Duration::from_millis(100))
        .expect_err("nothing answers");

    assert!(started.elapsed() < LONGEST_A_SIDE_WAITS);
    assert!(
        refusal.to_string().contains("did not answer tick 7"),
        "{refusal}"
    );
}

#[test]
fn an_engine_waiting_with_no_delta_published_returns_once_its_wait_runs_out() {
    let (engine, _helper) = a_channel_of_the_engine_and_its_helper();
    let started = Instant::now();

    engine
        .wait_for_a_delta_within(Duration::from_millis(50))
        .expect("the engine waits on its listener");

    assert!(started.elapsed() < LONGEST_A_SIDE_WAITS);
    assert_eq!(
        engine
            .answer_each_delta_received(|delta, _| Some(an_answer_to(delta)))
            .expect("nothing to answer"),
        0
    );
}

#[test]
fn each_service_carries_its_record_as_one_fixed_size_payload() {
    let (engine, _helper) = a_channel_of_the_engine_and_its_helper();
    let names = engine.service_names().clone();
    let services = frame_program_channel_services(
        &Iceoryx2Node::for_this_test_process().inner.lock(),
        &names,
        CreateOrOpen::Open,
    )
    .expect("the channel's services open");
    let delta_payload = services
        .delta
        .static_config()
        .message_type_details()
        .payload;
    let answer_payload = services
        .answer
        .static_config()
        .message_type_details()
        .payload;

    assert_eq!(delta_payload.variant(), TypeVariant::FixedSize);
    assert_eq!(
        delta_payload.size(),
        std::mem::size_of::<FrameProgramDelta>()
    );
    assert_eq!(answer_payload.variant(), TypeVariant::FixedSize);
    assert_eq!(
        answer_payload.size(),
        std::mem::size_of::<FrameProgramTickAnswered>()
    );
}

#[test]
fn the_shared_memory_a_runtime_wants_holds_a_channel_for_every_helper_a_project_holds() {
    assert_eq!(
        FRAME_PROGRAM_CHANNEL_SAMPLES_EACH_PUBLISHER_KEEPS,
        MOST_GRAPHICS_FRAMES_A_NODE_MAY_HAVE_IN_FLIGHT + 1 + 1 + 1,
        "a buffer of the frames in flight and one more, one borrowed, one loaned, no history"
    );
    let every_helper_of_a_project =
        FRAME_PROGRAM_CHANNEL_SHARED_MEMORY_BYTES_OF_ONE_NODE * HELPER_PROCESSES_A_PROJECT_MAY_HOLD;
    assert!(
        every_helper_of_a_project <= POSIX_SHARED_MEMORY_FREE_BYTES_A_RUNTIME_WANTS,
        "{HELPER_PROCESSES_A_PROJECT_MAY_HOLD} helpers' channels take {every_helper_of_a_project} \
         bytes, past the {POSIX_SHARED_MEMORY_FREE_BYTES_A_RUNTIME_WANTS} a runtime wants free"
    );
}

/// A helper's wait for its answer that a signal interrupts wakes it
/// spuriously: it waits on, and takes the answer once it comes.
///
/// Fail-without-fix: take the interrupted wait for a refused one, and the
/// tick is refused though its answer comes.
#[test]
fn a_helper_whose_wait_a_signal_interrupts_waits_on_for_its_answer() {
    let (engine, helper) = a_channel_of_the_engine_and_its_helper();
    let _engine_side = std::thread::spawn(move || {
        engine
            .wait_for_a_delta_within(LONGEST_A_SIDE_WAITS)
            .expect("the engine waits on its listener");
        std::thread::sleep(Duration::from_millis(200));
        engine
            .answer_each_delta_received(|delta, _| Some(an_answer_to(delta)))
            .expect("the engine answers the delta");
    });
    helper.its_next_wait().is_interrupted();

    let answered = helper
        .send_a_delta_and_wait_for_its_answer(|delta| delta.tick = 5, LONGEST_A_SIDE_WAITS)
        .expect("the helper waits on past the interrupted wait");

    assert_eq!(answered.tick, 5);
}
