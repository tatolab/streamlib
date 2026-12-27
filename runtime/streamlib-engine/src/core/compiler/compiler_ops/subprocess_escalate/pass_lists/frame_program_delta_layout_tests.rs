// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a retained program's per-frame values and selector choices are laid
//! out in a delta's arena, what a layout past the arena is refused for, and
//! how each tick's values are read back out of it.

use std::sync::atomic::{AtomicU32, Ordering};

use super::frame_program_delta_layout::{
    PassTakingValues, PerFrameValueKind, PerFrameValueToLayOut, ValueNotWithinTheArena,
    lay_out_the_arena,
};
use super::frame_program_resolved::{DrawCountsForOneTick, PassValuesForOneTick};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::PerFrameValueNumber;
use crate::iceoryx2::{
    FRAME_PROGRAM_DELTA_ARENA_BYTES, FrameProgramArenaValue, FrameProgramDrawCounts,
    FrameProgramGroupCount, FrameProgramViewportScissor,
};

/// The numbers [`a_value`] gives each value it makes: one of its own.
static NUMBERS_OF_VALUES_OF_THEIR_OWN: AtomicU32 = AtomicU32::new(1 << 16);

/// A value of `pass` no other pass reads.
fn a_value(
    pass: usize,
    pass_name: &str,
    taken_by: PassTakingValues,
    kind: PerFrameValueKind,
    size: u32,
) -> PerFrameValueToLayOut {
    a_value_numbered(
        NUMBERS_OF_VALUES_OF_THEIR_OWN.fetch_add(1, Ordering::Relaxed),
        pass,
        pass_name,
        taken_by,
        kind,
        size,
    )
}

/// The value numbered `value` as `pass` reads it.
fn a_value_numbered(
    value: u32,
    pass: usize,
    pass_name: &str,
    taken_by: PassTakingValues,
    kind: PerFrameValueKind,
    size: u32,
) -> PerFrameValueToLayOut {
    PerFrameValueToLayOut {
        pass,
        pass_name: pass_name.to_string(),
        taken_by,
        per_frame_value_number: PerFrameValueNumber(value),
        kind,
        size,
    }
}

fn shade_uniform_buffer() -> PerFrameValueKind {
    PerFrameValueKind::UniformBuffer {
        name: "shade".to_string(),
        binding: 3,
        patched_at_offsets: None,
    }
}

/// Each value starts at the next 16-byte boundary in the program's order,
/// each selector's choice is one byte after every value, and the arena is
/// as long as what it lays out.
#[test]
fn values_are_laid_out_sixteen_byte_aligned_and_each_choice_one_byte_after_them() {
    let layout = lay_out_the_arena(
        vec![
            a_value(
                0,
                "bloom",
                PassTakingValues::Dispatch,
                PerFrameValueKind::PushConstants,
                20,
            ),
            a_value(
                0,
                "bloom",
                PassTakingValues::Dispatch,
                PerFrameValueKind::GroupCount,
                12,
            ),
            a_value(
                2,
                "light",
                PassTakingValues::Draw,
                shade_uniform_buffer(),
                64,
            ),
            a_value(
                2,
                "light",
                PassTakingValues::Draw,
                PerFrameValueKind::DrawCounts,
                36,
            ),
        ],
        vec![("bloom_source".to_string(), 2), ("card".to_string(), 3)],
    )
    .expect("the layout fits the arena");
    assert_eq!(
        layout
            .values
            .iter()
            .map(|value| (value.pass, value.offset, value.size))
            .collect::<Vec<_>>(),
        vec![(0, 0, 20), (0, 32, 12), (2, 48, 64), (2, 112, 36)]
    );
    assert_eq!(
        layout
            .selectors
            .iter()
            .map(|selector| (selector.name.as_str(), selector.offset, selector.candidates))
            .collect::<Vec<_>>(),
        vec![("bloom_source", 148, 2), ("card", 149, 3)]
    );
    assert_eq!(layout.arena_bytes, 142);
}

/// A value ending past the arena is refused at declare naming the value and
/// its pass, with where it starts and ends; one that ends at the arena's
/// last byte is laid out.
///
/// Red with the check reverted: the overflowing value is laid out past the
/// arena, and the declaration is answered with a layout no delta can fill.
#[test]
fn an_arena_overflow_is_refused_at_declare_naming_the_slot() {
    let fitting = (FRAME_PROGRAM_DELTA_ARENA_BYTES - 16) as u32;
    lay_out_the_arena(
        vec![
            a_value(
                0,
                "first",
                PassTakingValues::Draw,
                PerFrameValueKind::PushConstants,
                16,
            ),
            a_value(
                1,
                "",
                PassTakingValues::Draw,
                shade_uniform_buffer(),
                fitting,
            ),
        ],
        Vec::new(),
    )
    .expect("a layout ending at the arena's last byte fits");

    let refusal = lay_out_the_arena(
        vec![
            a_value(
                0,
                "first",
                PassTakingValues::Draw,
                PerFrameValueKind::PushConstants,
                16,
            ),
            a_value(
                1,
                "lighting",
                PassTakingValues::Draw,
                shade_uniform_buffer(),
                fitting + 1,
            ),
        ],
        Vec::new(),
    )
    .expect_err("a value past the arena is refused")
    .to_string();
    assert!(
        refusal.contains(
            "the per-frame uniform buffer `shade` of pass `lighting` (pass 1), 16369 bytes at \
             byte 16, ends at byte 16385, past the 16384 bytes of a delta's arena"
        ),
        "the refusal names the slot that overflows: {refusal}"
    );
}

/// A selector's choice past the arena's last byte is refused naming the
/// selector, and one choosing among more candidates than a byte numbers is
/// refused naming how many.
#[test]
fn a_selector_past_the_arena_or_past_a_byte_of_candidates_is_refused_naming_it() {
    let filling = FRAME_PROGRAM_DELTA_ARENA_BYTES as u32;
    let refusal = lay_out_the_arena(
        vec![a_value(
            0,
            "",
            PassTakingValues::Draw,
            shade_uniform_buffer(),
            filling,
        )],
        vec![("card".to_string(), 2)],
    )
    .expect_err("a choice past the arena is refused")
    .to_string();
    assert!(
        refusal.contains("the choice of selector `card`, at byte 16384, is past the 16384 bytes"),
        "{refusal}"
    );
    let refusal = lay_out_the_arena(Vec::new(), vec![("many".to_string(), 257)])
        .expect_err("a selector of 257 candidates is refused")
        .to_string();
    assert!(
        refusal.contains("selector `many` chooses among 257 candidates"),
        "{refusal}"
    );
}

/// The values a tick runs with are read out of the arena at their offsets:
/// push constants and uniform buffers as bytes, draw counts and group counts
/// as little-endian words, a viewport and scissor as floats and words, and
/// each choice as its byte.
#[test]
fn a_tick_s_values_and_choices_are_read_out_of_the_arena_at_their_offsets() {
    let layout = lay_out_the_arena(
        vec![
            a_value(
                0,
                "",
                PassTakingValues::Draw,
                PerFrameValueKind::PushConstants,
                4,
            ),
            a_value(0, "", PassTakingValues::Draw, shade_uniform_buffer(), 16),
            a_value(
                0,
                "",
                PassTakingValues::Draw,
                PerFrameValueKind::DrawCounts,
                36,
            ),
            a_value(
                0,
                "",
                PassTakingValues::Draw,
                PerFrameValueKind::ViewportScissor,
                40,
            ),
            a_value(
                1,
                "",
                PassTakingValues::Dispatch,
                PerFrameValueKind::GroupCount,
                12,
            ),
        ],
        vec![("card".to_string(), 3)],
    )
    .expect("the layout fits");
    let mut arena = vec![0u8; FRAME_PROGRAM_DELTA_ARENA_BYTES];
    let mut put = |offset: u32, bytes: &[u8]| {
        arena[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
    };
    let offset_of = |index: usize| layout.values[index].offset;
    put(offset_of(0), &7u32.to_le_bytes());
    put(offset_of(1), &[9; 16]);
    put(layout.selectors[0].offset, &[2]);
    assert!(
        FrameProgramDrawCounts {
            vertex_count: 3,
            first_vertex: 1,
            index_count: 6,
            first_index: 2,
            vertex_offset: -4,
            first_range: 6,
            range_count: 7,
            instance_count: 2,
            first_instance: 5,
        }
        .write_into_the_arena(&mut arena, offset_of(2) as usize)
    );
    assert!(
        FrameProgramViewportScissor {
            viewport_x: 8.0,
            viewport_y: 4.0,
            viewport_width: 32.0,
            viewport_height: 16.0,
            viewport_min_depth: 0.0,
            viewport_max_depth: 1.0,
            scissor_x: -1,
            scissor_y: 2,
            scissor_width: 30,
            scissor_height: 14,
        }
        .write_into_the_arena(&mut arena, offset_of(3) as usize)
    );
    assert!(
        FrameProgramGroupCount { x: 4, y: 5, z: 6 }
            .write_into_the_arena(&mut arena, offset_of(4) as usize)
    );

    let values = layout
        .values_of_the_arena(&arena, 2)
        .expect("every value is within the arena");
    let Some(PassValuesForOneTick::Draw(draw)) = &values[0] else {
        panic!("pass 0 is handed a draw's values: {values:?}");
    };
    assert_eq!(draw.push_constants, Some(&7u32.to_le_bytes()[..]));
    assert_eq!(draw.uniform_buffers.len(), 1);
    assert_eq!(
        (
            draw.uniform_buffers[0].binding,
            draw.uniform_buffers[0].bytes
        ),
        (3, &[9u8; 16][..])
    );
    assert_eq!(
        draw.draw_counts,
        Some(DrawCountsForOneTick {
            vertex_count: 3,
            first_vertex: 1,
            index_count: 6,
            first_index: 2,
            vertex_offset: -4,
            first_range: 6,
            range_count: 7,
            instance_count: 2,
            first_instance: 5,
        })
    );
    let (viewport, scissor) = draw
        .viewport_and_scissor
        .expect("the draw is handed a viewport and scissor");
    assert_eq!(
        (
            viewport.x,
            viewport.y,
            viewport.width,
            viewport.height,
            viewport.max_depth
        ),
        (8.0, 4.0, 32.0, 16.0, 1.0)
    );
    assert_eq!(
        (scissor.x, scissor.y, scissor.width, scissor.height),
        (-1, 2, 30, 14)
    );
    let Some(PassValuesForOneTick::Dispatch(dispatch)) = &values[1] else {
        panic!("pass 1 is handed a dispatch's values: {values:?}");
    };
    assert_eq!(dispatch.group_count, Some([4, 5, 6]));
    assert_eq!(layout.choices_of_the_arena(&arena), Ok(&[2u8][..]));
}

/// A value or a choice that does not end within the arena a tick hands
/// over, or a value of a pass past the program's, is refused rather than
/// read as zeros.
///
/// Red with the reads falling back to zeros: the short arena's draw counts
/// read as a draw of no vertex, and its choice as the first candidate.
#[test]
fn a_value_or_choice_past_the_arena_is_refused_rather_than_read_as_zero() {
    let layout = lay_out_the_arena(
        vec![
            a_value(
                0,
                "",
                PassTakingValues::Draw,
                PerFrameValueKind::PushConstants,
                4,
            ),
            a_value(
                0,
                "",
                PassTakingValues::Draw,
                PerFrameValueKind::DrawCounts,
                36,
            ),
        ],
        vec![("card".to_string(), 3)],
    )
    .expect("the layout fits");
    let whole = vec![0u8; layout.arena_bytes as usize];
    assert!(layout.values_of_the_arena(&whole, 1).is_ok());
    assert_eq!(layout.choices_of_the_arena(&whole), Ok(&[0u8][..]));
    let short = &whole[..20];
    assert_eq!(
        layout.values_of_the_arena(short, 1).map(|_| ()),
        Err(ValueNotWithinTheArena)
    );
    assert_eq!(
        layout.choices_of_the_arena(short),
        Err(ValueNotWithinTheArena)
    );
    assert_eq!(
        layout.values_of_the_arena(&whole, 0).map(|_| ()),
        Err(ValueNotWithinTheArena),
        "a value of a pass past the program's is refused"
    );
}

/// The push constants every material's draw reads, 124 bytes, as Scene
/// Render's draws of 33 materials share them, each draw with a uniform
/// buffer of its own.
fn thirty_three_draws_sharing_their_push_constants(
    uniform_buffer_bytes: u32,
) -> Vec<PerFrameValueToLayOut> {
    const SHARED_PUSH_CONSTANTS: u32 = 0;
    (0..33)
        .flat_map(|pass| {
            [
                a_value_numbered(
                    SHARED_PUSH_CONSTANTS,
                    pass,
                    "materialx",
                    PassTakingValues::Draw,
                    PerFrameValueKind::PushConstants,
                    124,
                ),
                a_value_numbered(
                    1 + pass as u32,
                    pass,
                    "materialx",
                    PassTakingValues::Draw,
                    shade_uniform_buffer(),
                    uniform_buffer_bytes,
                ),
            ]
        })
        .collect()
}

/// A value many passes read is laid out once, every pass reading it at its
/// one offset, and a value read by one pass after it at the next boundary.
///
/// Red with each pass's value laid out at an offset of its own: the push
/// constants take 33 places, 128 bytes apart.
#[test]
fn a_value_many_passes_read_is_laid_out_once_at_one_offset_they_all_read() {
    let layout = lay_out_the_arena(
        thirty_three_draws_sharing_their_push_constants(16),
        Vec::new(),
    )
    .expect("the layout fits");

    let push_constants: Vec<u32> = layout
        .values
        .iter()
        .filter(|value| value.kind == PerFrameValueKind::PushConstants)
        .map(|value| value.offset)
        .collect();
    assert_eq!(push_constants, vec![0; 33], "one offset for every pass");
    let uniform_buffers: Vec<u32> = layout
        .values
        .iter()
        .filter(|value| value.kind == shade_uniform_buffer())
        .map(|value| value.offset)
        .collect();
    assert_eq!(
        uniform_buffers,
        (0..33).map(|pass| 128 + 16 * pass).collect::<Vec<_>>(),
        "each draw's own value after the shared one"
    );
    assert_eq!(layout.arena_bytes, 128 + 33 * 16);

    let mut arena = vec![0u8; layout.arena_bytes as usize];
    arena[..124].copy_from_slice(&[5; 124]);
    let values = layout
        .values_of_the_arena(&arena, 33)
        .expect("every value is within the arena");
    for (pass, values) in values.iter().enumerate() {
        let Some(PassValuesForOneTick::Draw(draw)) = values else {
            panic!("pass {pass} is handed a draw's values: {values:?}");
        };
        assert_eq!(
            draw.push_constants,
            Some(&[5u8; 124][..]),
            "pass {pass} reads the shared push constants"
        );
    }
}

/// Draws whose values take more than the arena counted once for each pass
/// reading them fit once a value they share is counted once.
///
/// Red with each pass's value laid out at an offset of its own: 33 × (128 +
/// 400) bytes end past the 16 KiB arena and the declaration is refused.
#[test]
fn draws_past_the_arena_counted_for_each_pass_fit_once_their_shared_value_is_laid_out_once() {
    let values = thirty_three_draws_sharing_their_push_constants(400);
    let counted_for_each_pass: u32 = values
        .iter()
        .map(|value| value.size.next_multiple_of(16))
        .sum();
    assert!(
        counted_for_each_pass as usize > FRAME_PROGRAM_DELTA_ARENA_BYTES,
        "{counted_for_each_pass} bytes counted for each pass"
    );

    let layout = lay_out_the_arena(values, Vec::new()).expect("the shared layout fits the arena");

    assert_eq!(layout.arena_bytes, 128 + 32 * 400 + 400);
}

/// A value two passes read at two sizes, or one takes as bytes and another
/// as draw counts, is refused naming both passes, the value and how each
/// takes it.
#[test]
fn one_value_read_at_two_sizes_or_as_two_kinds_is_refused_naming_both_passes() {
    let two_sizes = lay_out_the_arena(
        vec![
            a_value_numbered(
                4,
                0,
                "sky",
                PassTakingValues::Draw,
                PerFrameValueKind::PushConstants,
                64,
            ),
            a_value_numbered(
                4,
                1,
                "ground",
                PassTakingValues::Draw,
                shade_uniform_buffer(),
                32,
            ),
        ],
        Vec::new(),
    )
    .expect_err("one value at two sizes is refused")
    .to_string();
    assert!(
        two_sizes.contains(
            "pass `ground` (pass 1) reads per-frame value 4 as 32 bytes of bytes for its uniform \
             buffer `shade`, and pass `sky` (pass 0) as 64 bytes of bytes for its push constants; \
             every pass reads one value at one size, as one kind"
        ),
        "{two_sizes}"
    );

    let two_kinds = lay_out_the_arena(
        vec![
            a_value_numbered(
                2,
                0,
                "",
                PassTakingValues::Draw,
                PerFrameValueKind::DrawCounts,
                36,
            ),
            a_value_numbered(
                2,
                1,
                "",
                PassTakingValues::Draw,
                PerFrameValueKind::PushConstants,
                36,
            ),
        ],
        Vec::new(),
    )
    .expect_err("one value as two kinds is refused")
    .to_string();
    assert!(
        two_kinds.contains(
            "pass 1 reads per-frame value 2 as 36 bytes of bytes for its push constants, and \
             pass 0 as 36 bytes of draw counts for its draw counts"
        ),
        "{two_kinds}"
    );
}

/// A value two draws write into their uniform buffers' declared bytes is
/// laid out once, by its own bytes rather than the buffers', and each draw
/// is handed it with the offsets it is written at.
///
/// Red with the offsets left behind: each draw is handed the value as its
/// whole uniform buffer.
#[test]
fn a_value_patched_into_two_draws_uniform_buffers_is_laid_out_once_and_handed_with_its_offsets() {
    let patched = |offsets: &[u32]| PerFrameValueKind::UniformBuffer {
        name: "pixelCB".to_string(),
        binding: 1,
        patched_at_offsets: Some(std::sync::Arc::from(offsets)),
    };
    let layout = lay_out_the_arena(
        vec![
            a_value_numbered(
                0,
                0,
                "materialx",
                PassTakingValues::Draw,
                patched(&[16, 288]),
                12,
            ),
            a_value_numbered(
                0,
                1,
                "materialx",
                PassTakingValues::Draw,
                patched(&[16]),
                12,
            ),
        ],
        Vec::new(),
    )
    .expect("the layout fits");
    assert_eq!(layout.arena_bytes, 12, "the eye, once");

    let arena: Vec<u8> = (1..=12).collect();
    let values = layout
        .values_of_the_arena(&arena, 2)
        .expect("every value is within the arena");
    for (pass, offsets) in [(0, vec![16, 288]), (1, vec![16])] {
        let Some(PassValuesForOneTick::Draw(draw)) = &values[pass] else {
            panic!("pass {pass} is handed a draw's values: {values:?}");
        };
        assert_eq!(draw.uniform_buffers.len(), 1);
        assert_eq!(draw.uniform_buffers[0].binding, 1);
        assert_eq!(draw.uniform_buffers[0].bytes, &arena[..]);
        assert_eq!(
            draw.uniform_buffers[0].patched_at_offsets.as_deref(),
            Some(&offsets[..]),
            "pass {pass}"
        );
    }
}
