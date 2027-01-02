// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::mpsc;
use std::time::Instant;

use streamlib::sdk::iceoryx2::{
    FRAME_PROGRAM_DELTA_ARENA_BYTES, FRAME_PROGRAM_DELTA_IMPORTED_SLOTS,
    FrameProgramAnsweredExportedFrame, FrameProgramAnsweredGpuTime, FrameProgramChannelOfTheEngine,
    FrameProgramDeltaImportedSlot, FrameProgramPassEnableBits, FrameProgramTickOutcome,
    FrameProgramTickRefusal,
};

use super::*;

/// Longest either side of a test's channel waits on the other.
const LONGEST_A_SIDE_WAITS: Duration = Duration::from_secs(5);

/// A parent's side of a new channel, and this helper's opened by the
/// names the parent's side was created under.
fn a_parent_and_its_helpers_channel() -> (
    FrameProgramChannelOfTheEngine,
    HelperProcessFrameProgramChannel,
) {
    let service_names =
        FrameProgramChannelServiceNames::of_a_new_channel_of("wheel-frame-program-test");
    let parent = Iceoryx2Node::for_this_test_process()
        .create_frame_program_channel_of_the_engine(service_names.clone())
        .expect("the parent creates the channel");
    let helper = HelperProcessFrameProgramChannel::opened_on(
        &Iceoryx2Node::for_this_test_process(),
        service_names,
    )
    .expect("the helper opens the channel its parent named");
    (parent, helper)
}

/// Every field of `delta`, each imported slot and each arena byte set to
/// a value of its own.
fn fill_every_field(delta: &mut FrameProgramDelta) {
    delta.program_id = u64::MAX - 3;
    delta.epoch = 0x0A0B_0C0D;
    delta.layout_version = 1;
    delta.tick = 1 << 40;
    delta.frame_number = 12_345;
    delta.name_the_beat_tick(Some(-3));
    delta.extent = [3840, 2160];
    delta.arena_bytes_used = FRAME_PROGRAM_DELTA_ARENA_BYTES as u32;
    delta.pass_enabled = FrameProgramPassEnableBits::from_words([u64::MAX - 1, 0x8000_0001]);
    delta.history_reset = 1 << 63;
    for (place, slot) in delta.imported.iter_mut().enumerate() {
        *slot = FrameProgramDeltaImportedSlot {
            pool: [place as u8 + 1; 16],
            slot: place as u32 * 3,
            ready_or_previous: 0,
            generation: place as u64 + 100,
        };
    }
    for (place, byte) in delta.arena.iter_mut().enumerate() {
        *byte = (place * 7 % 256) as u8;
    }
}

/// The answer the parent makes of `delta`: every field, each exported
/// frame and each GPU time a value of its own.
fn the_answer_to(delta: &FrameProgramDelta) -> FrameProgramTickAnswered {
    let mut answered = FrameProgramTickAnswered::of(
        delta.program_id,
        delta.epoch,
        delta.tick,
        FrameProgramTickOutcome::Refused,
    )
    .refusing(FrameProgramTickRefusal::ImportedFrameRetired, None, Some(7));
    answered.current_epoch = delta.epoch + 2;
    answered.batch_number = 99;
    answered.cpu_ns_through_the_submit = 1_000;
    answered.gpu_wait_ns = 2_000;
    answered.binding_resolution_ns = 3_000;
    for (place, exported) in answered.exported.iter_mut().enumerate() {
        *exported = FrameProgramAnsweredExportedFrame {
            export_index: place as u32,
            ..FrameProgramAnsweredExportedFrame::NONE
        };
        exported.body.fill(place as u8 + 10);
    }
    answered.exported_count = answered.exported.len() as u32;
    for (place, time) in answered.gpu_times.iter_mut().enumerate() {
        *time = FrameProgramAnsweredGpuTime {
            tick: delta.tick - 1,
            pass: place as u16,
            pad: [0; 2],
            passes_left_out: 0,
            gpu_ns: place as u64 * 11,
        };
    }
    answered.gpu_times_count = answered.gpu_times.len() as u32;
    answered
}

/// A delta laid out as the parent reads it crosses the channel byte for
/// byte, and the answer the parent writes comes back byte for byte.
#[test]
fn a_ticks_delta_and_its_answer_cross_the_channel_whole() {
    let (parent, helper) = a_parent_and_its_helpers_channel();
    let (deltas_received_tx, deltas_received) = mpsc::channel();
    let _parent_side = std::thread::spawn(move || {
        parent
            .wait_for_a_delta()
            .expect("the parent waits on its listener");
        parent
            .answer_each_delta_received(|delta, _| {
                let _ = deltas_received_tx.send(*delta);
                Some(the_answer_to(delta))
            })
            .expect("the parent answers each delta");
    });

    let answered = helper
        .run_a_tick(None, fill_every_field)
        .expect("the parent answers the tick");

    let mut sent = FrameProgramDelta::zeroed();
    fill_every_field(&mut sent);
    let received = deltas_received
        .recv_timeout(LONGEST_A_SIDE_WAITS)
        .expect("the parent received the delta");
    assert_eq!(received, sent, "the delta crossed byte for byte");
    assert_eq!(
        received.imported[FRAME_PROGRAM_DELTA_IMPORTED_SLOTS - 1].generation,
        100 + FRAME_PROGRAM_DELTA_IMPORTED_SLOTS as u64 - 1,
        "the last imported slot crossed"
    );
    assert_eq!(
        answered,
        the_answer_to(&sent),
        "the answer crossed byte for byte"
    );
}

/// A tick the parent never answers is refused once its bounded wait runs
/// out, naming the tick.
#[test]
fn a_tick_its_parent_never_answers_is_refused_once_its_wait_runs_out() {
    let (_parent, helper) = a_parent_and_its_helpers_channel();
    let started = Instant::now();

    let refusal = helper
        .run_a_tick_waiting_at_most(
            |delta| {
                delta.program_id = 5;
                delta.tick = 8;
            },
            Duration::from_millis(100),
        )
        .expect_err("nothing answers");

    assert!(started.elapsed() < LONGEST_A_SIDE_WAITS);
    assert!(refusal.contains("tick 8 of frame program 5"), "{refusal}");
}

/// A channel no parent created is refused by name.
#[test]
fn a_channel_no_parent_created_is_refused_naming_its_service() {
    let refusal = HelperProcessFrameProgramChannel::opened_on(
        &Iceoryx2Node::for_this_test_process(),
        FrameProgramChannelServiceNames {
            delta: "streamlib/frame-program/never-created/delta".to_string(),
            answer: "streamlib/frame-program/never-created/answer".to_string(),
        },
    )
    .err()
    .expect("nothing created the channel");

    assert!(
        refusal.contains("streamlib/frame-program/never-created/delta"),
        "{refusal}"
    );
}
