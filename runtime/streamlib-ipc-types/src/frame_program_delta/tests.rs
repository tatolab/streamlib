// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_frame_program_delta_is_its_header_resets_imports_and_arena_at_their_offsets() {
    use std::mem::offset_of;
    assert_eq!(std::mem::size_of::<FrameProgramDelta>(), 17_120);
    assert_eq!(std::mem::align_of::<FrameProgramDelta>(), 8);
    assert_eq!(
        [
            offset_of!(FrameProgramDelta, program_id),
            offset_of!(FrameProgramDelta, epoch),
            offset_of!(FrameProgramDelta, layout_version),
            offset_of!(FrameProgramDelta, tick),
            offset_of!(FrameProgramDelta, frame_number),
            offset_of!(FrameProgramDelta, extent),
            offset_of!(FrameProgramDelta, arena_bytes_used),
            offset_of!(FrameProgramDelta, flags),
            offset_of!(FrameProgramDelta, pass_enabled),
            offset_of!(FrameProgramDelta, history_reset),
            offset_of!(FrameProgramDelta, beat_tick_index),
            offset_of!(FrameProgramDelta, imported),
            offset_of!(FrameProgramDelta, message_that_brought_each_import),
            offset_of!(FrameProgramDelta, writes_of_brought_frames),
            offset_of!(FrameProgramDelta, arena),
        ],
        [0, 8, 12, 16, 24, 32, 40, 44, 48, 64, 72, 80, 592, 720, 736]
    );
    assert_eq!(std::mem::size_of::<FrameProgramDeltaImportedSlot>(), 32);
    assert_eq!(
        [
            offset_of!(FrameProgramDeltaImportedSlot, pool),
            offset_of!(FrameProgramDeltaImportedSlot, slot),
            offset_of!(FrameProgramDeltaImportedSlot, ready_or_previous),
            offset_of!(FrameProgramDeltaImportedSlot, generation),
        ],
        [0, 16, 20, 24]
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <FrameProgramDelta as ZeroCopySend>::type_name() },
        "FrameProgramDelta"
    );
}

#[test]
fn a_frame_program_tick_answer_is_its_outcome_refusal_timings_socket_bytes_exports_gpu_times_imports_and_pixel_buffers_read_at_their_offsets()
 {
    use std::mem::offset_of;
    assert_eq!(std::mem::size_of::<FrameProgramTickAnswered>(), 2_568);
    assert_eq!(std::mem::align_of::<FrameProgramTickAnswered>(), 8);
    assert_eq!(
        [
            offset_of!(FrameProgramTickAnswered, program_id),
            offset_of!(FrameProgramTickAnswered, tick),
            offset_of!(FrameProgramTickAnswered, epoch),
            offset_of!(FrameProgramTickAnswered, outcome),
            offset_of!(FrameProgramTickAnswered, refusal_reason),
            offset_of!(FrameProgramTickAnswered, refused_pass),
            offset_of!(FrameProgramTickAnswered, refused_subject),
            offset_of!(FrameProgramTickAnswered, current_epoch),
            offset_of!(FrameProgramTickAnswered, exported_count),
            offset_of!(FrameProgramTickAnswered, gpu_times_count),
            offset_of!(FrameProgramTickAnswered, gpu_times_lost),
            offset_of!(FrameProgramTickAnswered, frames_in_flight),
            offset_of!(FrameProgramTickAnswered, batch_number),
            offset_of!(FrameProgramTickAnswered, cpu_ns_through_the_submit),
            offset_of!(FrameProgramTickAnswered, gpu_wait_ns),
            offset_of!(FrameProgramTickAnswered, binding_resolution_ns),
            offset_of!(
                FrameProgramTickAnswered,
                bytes_read_from_the_helpers_sockets
            ),
            offset_of!(FrameProgramTickAnswered, handled_ns),
            offset_of!(FrameProgramTickAnswered, decode_ns),
            offset_of!(
                FrameProgramTickAnswered,
                bytes_of_requests_read_from_the_helpers_sockets
            ),
            offset_of!(FrameProgramTickAnswered, host_waits_on_gpu_work_ns),
            offset_of!(
                FrameProgramTickAnswered,
                host_waits_on_gpu_work_in_the_submission_ns
            ),
            offset_of!(FrameProgramTickAnswered, exported),
            offset_of!(FrameProgramTickAnswered, gpu_times),
            offset_of!(FrameProgramTickAnswered, imports_read),
            offset_of!(
                FrameProgramTickAnswered,
                pixel_buffers_read_after_the_answer
            ),
        ],
        [
            0, 8, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 72, 80, 88, 96, 104, 112, 120,
            128, 136, 488, 2_024, 2_536
        ]
    );
    assert_eq!(
        [
            std::mem::size_of::<FrameProgramAnsweredExportedFrame>(),
            offset_of!(FrameProgramAnsweredExportedFrame, export_index),
            offset_of!(FrameProgramAnsweredExportedFrame, body),
        ],
        [44, 0, 4]
    );
    assert_eq!(
        [
            std::mem::size_of::<FrameProgramAnsweredGpuTime>(),
            offset_of!(FrameProgramAnsweredGpuTime, tick),
            offset_of!(FrameProgramAnsweredGpuTime, pass),
            offset_of!(FrameProgramAnsweredGpuTime, passes_left_out),
            offset_of!(FrameProgramAnsweredGpuTime, gpu_ns),
        ],
        [24, 0, 8, 12, 16]
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <FrameProgramTickAnswered as ZeroCopySend>::type_name() },
        "FrameProgramTickAnswered"
    );
}

/// Any index names a tick, the zeroth and those before it too, and a delta of a
/// run on none names none; an index without its flag names nothing a delta may.
#[test]
fn a_beat_tick_is_named_by_its_flag_and_not_by_its_index() {
    let mut delta = FrameProgramDelta::zeroed();
    assert_eq!(delta.beat_tick(), None);
    assert!(delta.names_only_what_its_flags_say());
    for beat_tick in [Some(0), Some(-3), Some(i64::MAX), None] {
        delta.name_the_beat_tick(beat_tick);
        assert_eq!(delta.beat_tick(), beat_tick);
        assert!(delta.names_only_what_its_flags_say(), "{beat_tick:?}");
    }
    delta.beat_tick_index = -3;
    assert!(
        !delta.names_only_what_its_flags_say(),
        "its flag is missing"
    );
    delta.beat_tick_index = 0;
    delta.flags = 1 << 1;
    assert!(
        !delta.names_only_what_its_flags_say(),
        "no delta has the flag"
    );
}

#[test]
fn enable_bits_are_read_and_set_by_their_number() {
    let mut bits = FrameProgramPassEnableBits::NONE;
    bits.enable(0);
    bits.enable(70);
    bits.enable(127);
    bits.enable(FrameProgramPassEnableBits::BITS);
    assert_eq!(bits.words(), [1, (1 << 6) | (1 << 63)]);
    assert_eq!(
        FrameProgramPassEnableBits::from_words(bits.words()),
        bits,
        "the words a helper packs read back as the bits"
    );
    assert!(bits.enables(70) && bits.enables(127) && !bits.enables(1));
    assert!(
        !bits.enables(FrameProgramPassEnableBits::BITS),
        "a delta holds 128 enable bits"
    );
    assert_eq!(FrameProgramPassEnableBits::BITS, 128);
    assert_eq!(
        FrameProgramPassEnableBits::BITS as usize,
        FRAME_PROGRAM_DELTA_ENABLE_BITS
    );
    assert!(
        (0..FrameProgramPassEnableBits::BITS)
            .all(|bit| FrameProgramPassEnableBits::ALL.enables(bit))
    );
    let mut delta = FrameProgramDelta::zeroed();
    delta.pass_enabled = bits;
    assert!(delta.pass_enabled.enables(70));
    assert_eq!(
        // SAFETY: reads the pinned name of a record of two words.
        unsafe { <FrameProgramPassEnableBits as ZeroCopySend>::type_name() },
        "FrameProgramPassEnableBits"
    );
}

/// A refusal is written into an answer through one builder: a pass or a
/// subject named, and the sentinel where it names none.
#[test]
fn a_refusal_names_its_pass_and_subject_or_the_sentinel() {
    let answered = FrameProgramTickAnswered::of(1, 2, 3, FrameProgramTickOutcome::Refused)
        .refusing(FrameProgramTickRefusal::RunRefused, Some(4), None);
    assert_eq!(answered.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        answered.refusal(),
        Some(FrameProgramTickRefusal::RunRefused)
    );
    assert_eq!(
        (answered.refused_pass, answered.refused_subject),
        (4, FRAME_PROGRAM_ANSWER_NAMES_NONE)
    );
    let answered = FrameProgramTickAnswered::of(1, 2, 3, FrameProgramTickOutcome::Invalidated)
        .refusing(FrameProgramTickRefusal::ResourceReleased, None, Some(7));
    assert_eq!(
        (answered.refused_pass, answered.refused_subject),
        (FRAME_PROGRAM_ANSWER_NAMES_NONE, 7)
    );
}

/// The GPU's time on a whole tick rides among the times of its passes, in an
/// entry naming the sentinel place, which no entry of a pass names.
#[test]
fn a_whole_tick_s_gpu_time_is_an_entry_naming_the_whole_tick_sentinel_pass() {
    let whole = FrameProgramAnsweredGpuTime::of_the_whole_tick(9, 1_500, 4);
    assert_eq!(
        (whole.tick, whole.pass, whole.gpu_ns, whole.passes_left_out),
        (9, FRAME_PROGRAM_ANSWER_WHOLE_TICK_PASS, 1_500, 4)
    );
    assert!(whole.is_of_the_whole_tick());
    let one_pass = FrameProgramAnsweredGpuTime::of_a_pass(9, 3, 700).expect("a pass's place");
    assert_eq!((one_pass.tick, one_pass.pass, one_pass.gpu_ns), (9, 3, 700));
    assert!(!one_pass.is_of_the_whole_tick());
    assert_eq!(
        FrameProgramAnsweredGpuTime::of_a_pass(9, FRAME_PROGRAM_ANSWER_WHOLE_TICK_PASS, 700),
        None,
        "no pass takes the sentinel's place"
    );
    assert_eq!(FRAME_PROGRAM_ANSWER_WHOLE_TICK_PASS, u16::MAX);
}

/// An exported frame carries a GPU pool slot frame's descriptor body and
/// reads it back whole; an imported slot names the frame of the same body.
#[test]
fn an_exported_frame_and_an_imported_slot_carry_a_pool_slot_frame() {
    let frame = crate::GpuPoolSlotFrameDescriptorBody {
        pool: [9; 16],
        slot: 3,
        generation: 41,
        timeline_value: 77,
        image_layout: 5,
    };
    let exported = FrameProgramAnsweredExportedFrame::of(2, &frame);
    assert_eq!(exported.export_index, 2);
    assert_eq!(exported.gpu_pool_slot_frame(), frame);
    let imported = FrameProgramDeltaImportedSlot {
        pool: [9; 16],
        slot: 3,
        ready_or_previous: 0,
        generation: 41,
    };
    assert_eq!(
        crate::GpuPoolSlotFrameDescriptorBody::from(imported),
        crate::GpuPoolSlotFrameDescriptorBody {
            timeline_value: 0,
            image_layout: 0,
            ..frame
        }
    );
}

#[test]
fn an_answer_s_outcome_and_refusal_codes_read_back_as_what_they_name() {
    for outcome in [
        FrameProgramTickOutcome::Submitted,
        FrameProgramTickOutcome::Completed,
        FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget,
        FrameProgramTickOutcome::EveryOutputSlotHeld,
        FrameProgramTickOutcome::StaleEpoch,
        FrameProgramTickOutcome::Invalidated,
        FrameProgramTickOutcome::Refused,
    ] {
        assert_eq!(
            FrameProgramTickAnswered::of(1, 2, 3, outcome).outcome(),
            Some(outcome)
        );
        assert_eq!(
            FrameProgramTickOutcome::try_from(outcome as u32),
            Ok(outcome)
        );
    }
    assert_eq!(
        FrameProgramTickOutcome::try_from(0),
        Err(UnknownFrameProgramCode(0))
    );
    for code in 0..=14 {
        let refusal = FrameProgramTickRefusal::try_from(code).expect("a refusal's code");
        assert_eq!(refusal as u32, code);
        let mut answered = FrameProgramTickAnswered::of(1, 2, 3, FrameProgramTickOutcome::Refused);
        answered.refusal_reason = code;
        assert_eq!(answered.refusal(), Some(refusal));
    }
    assert_eq!(
        FrameProgramTickRefusal::try_from(15),
        Err(UnknownFrameProgramCode(15))
    );
}

#[test]
fn each_arena_value_is_its_four_byte_fields_in_order_with_no_padding() {
    use std::mem::offset_of;
    assert_eq!(
        [
            FRAME_PROGRAM_DRAW_COUNTS_BYTES,
            offset_of!(FrameProgramDrawCounts, vertex_count),
            offset_of!(FrameProgramDrawCounts, first_vertex),
            offset_of!(FrameProgramDrawCounts, index_count),
            offset_of!(FrameProgramDrawCounts, first_index),
            offset_of!(FrameProgramDrawCounts, vertex_offset),
            offset_of!(FrameProgramDrawCounts, instance_count),
            offset_of!(FrameProgramDrawCounts, first_instance),
            offset_of!(FrameProgramDrawCounts, first_range),
            offset_of!(FrameProgramDrawCounts, range_count),
        ],
        [36, 0, 4, 8, 12, 16, 20, 24, 28, 32]
    );
    assert_eq!(
        [
            FRAME_PROGRAM_VIEWPORT_SCISSOR_BYTES,
            offset_of!(FrameProgramViewportScissor, viewport_x),
            offset_of!(FrameProgramViewportScissor, viewport_y),
            offset_of!(FrameProgramViewportScissor, viewport_width),
            offset_of!(FrameProgramViewportScissor, viewport_height),
            offset_of!(FrameProgramViewportScissor, viewport_min_depth),
            offset_of!(FrameProgramViewportScissor, viewport_max_depth),
            offset_of!(FrameProgramViewportScissor, scissor_x),
            offset_of!(FrameProgramViewportScissor, scissor_y),
            offset_of!(FrameProgramViewportScissor, scissor_width),
            offset_of!(FrameProgramViewportScissor, scissor_height),
        ],
        [40, 0, 4, 8, 12, 16, 20, 24, 28, 32, 36]
    );
    assert_eq!(
        [
            FRAME_PROGRAM_GROUP_COUNT_BYTES,
            offset_of!(FrameProgramGroupCount, x),
            offset_of!(FrameProgramGroupCount, y),
            offset_of!(FrameProgramGroupCount, z),
        ],
        [12, 0, 4, 8]
    );
}

/// A value written at an unaligned offset reads back as written, its bytes
/// little-endian in its fields' order; one that does not end within the
/// arena is neither written nor read.
#[test]
fn an_arena_value_reads_back_at_any_offset_and_never_past_the_arena() {
    let mut arena = [0u8; 64];
    let counts = FrameProgramDrawCounts {
        vertex_count: 3,
        first_vertex: 1,
        index_count: 6,
        first_index: 2,
        vertex_offset: -4,
        instance_count: 2,
        first_instance: 5,
        first_range: 7,
        range_count: 9,
    };
    assert!(counts.write_into_the_arena(&mut arena, 1));
    assert_eq!(&arena[1..5], &3u32.to_le_bytes());
    assert_eq!(&arena[17..21], &(-4i32).to_le_bytes());
    assert_eq!(
        FrameProgramDrawCounts::read_from_the_arena(&arena, 1),
        Some(counts)
    );
    let viewport_and_scissor = FrameProgramViewportScissor {
        viewport_x: 8.0,
        viewport_y: 4.0,
        viewport_width: 32.0,
        viewport_height: 16.0,
        viewport_min_depth: 0.0,
        viewport_max_depth: 1.0,
        scissor_x: 1,
        scissor_y: 2,
        scissor_width: 30,
        scissor_height: 14,
    };
    assert!(viewport_and_scissor.write_into_the_arena(&mut arena, 24));
    assert_eq!(&arena[32..36], &32.0f32.to_le_bytes());
    assert_eq!(
        FrameProgramViewportScissor::read_from_the_arena(&arena, 24),
        Some(viewport_and_scissor)
    );
    let untouched = arena;
    let group_count = FrameProgramGroupCount { x: 4, y: 5, z: 6 };
    assert!(!group_count.write_into_the_arena(&mut arena, 53));
    assert_eq!(arena, untouched, "a value past the arena writes nothing");
    assert!(!group_count.write_into_the_arena(&mut arena, usize::MAX));
    assert_eq!(
        FrameProgramGroupCount::read_from_the_arena(&arena, 53),
        None
    );
    assert_eq!(
        FrameProgramGroupCount::read_from_the_arena(&arena, usize::MAX),
        None
    );
    assert!(group_count.write_into_the_arena(&mut arena, 52));
    assert_eq!(
        FrameProgramGroupCount::read_from_the_arena(&arena, 52),
        Some(group_count)
    );
}

#[test]
fn an_enable_bit_cleared_by_its_number_leaves_every_other_set() {
    let mut bits = FrameProgramPassEnableBits::ALL;
    bits.disable(FrameProgramPassEnableBits::BITS);
    bits.enable(FrameProgramPassEnableBits::BITS);
    assert_eq!(
        bits,
        FrameProgramPassEnableBits::ALL,
        "a bit past the last clears and sets nothing"
    );
    let mut none = FrameProgramPassEnableBits::NONE;
    none.enable(FrameProgramPassEnableBits::BITS);
    assert_eq!(none, FrameProgramPassEnableBits::NONE);
    bits.disable(0);
    bits.disable(70);
    assert_eq!(bits.words(), [u64::MAX - 1, u64::MAX - (1 << 6)]);
    assert!(!bits.enables(0) && !bits.enables(70) && bits.enables(1) && bits.enables(127));
    bits.enable(70);
    assert!(bits.enables(70), "a bit cleared is set again");
}

#[test]
fn a_group_count_is_made_of_its_three_counts_in_order() {
    assert_eq!(
        FrameProgramGroupCount::from((4, 2, 1)),
        FrameProgramGroupCount { x: 4, y: 2, z: 1 }
    );
}

/// Two slots name one frame by its pool, slot and generation, though one may
/// be read as the frame before it.
///
/// Red with whole slots compared: the frame an answer names is not the one a
/// delta named ready-or-previous. Red with the generation left out: the next
/// frame of a slot is taken for the one before.
#[test]
fn slots_name_one_frame_by_its_pool_slot_and_generation() {
    let named = FrameProgramDeltaImportedSlot {
        pool: [9; 16],
        slot: 3,
        ready_or_previous: 1,
        generation: 41,
    };
    let read_as_it_is = FrameProgramDeltaImportedSlot {
        ready_or_previous: 0,
        ..named
    };
    assert!(named.names_the_same_frame_as(&read_as_it_is));
    for another_frame in [
        FrameProgramDeltaImportedSlot {
            pool: [8; 16],
            ..named
        },
        FrameProgramDeltaImportedSlot { slot: 4, ..named },
        FrameProgramDeltaImportedSlot {
            generation: 42,
            ..named
        },
    ] {
        assert!(!named.names_the_same_frame_as(&another_frame));
    }
}

/// An answer naming no pixel buffer names none, the place 0 among them, and
/// one naming some names those before the first unfilled entry.
///
/// Red with the entries an answer starts from zeroed: every answer names the
/// program's first resource.
#[test]
fn an_answer_names_the_pixel_buffers_read_after_it_and_no_others() {
    let mut answered = FrameProgramTickAnswered::of(1, 2, 3, FrameProgramTickOutcome::Submitted);
    let named = |answered: &FrameProgramTickAnswered| -> Vec<u32> {
        answered
            .resources_of_the_pixel_buffers_read_after_the_answer()
            .collect()
    };
    assert_eq!(named(&answered), Vec::<u32>::new());
    answered.pixel_buffers_read_after_the_answer[..2].copy_from_slice(&[5, 0]);
    assert_eq!(named(&answered), vec![5, 0]);
    answered.pixel_buffers_read_after_the_answer = [4; FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ];
    assert_eq!(
        named(&answered),
        vec![4; FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ]
    );
}
