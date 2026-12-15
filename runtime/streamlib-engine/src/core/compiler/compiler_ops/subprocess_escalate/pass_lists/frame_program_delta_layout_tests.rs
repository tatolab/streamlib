// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a retained program's per-frame values and selector choices are laid
//! out in a delta's arena, what a layout past the arena is refused for, and
//! how each tick's values are read back out of it.

use super::frame_program_delta_layout::{
    PassTakingValues, PerFrameValueKind, PerFrameValueToLayOut, ValueNotWithinTheArena,
    lay_out_the_arena,
};
use super::frame_program_resolved::{DrawCountsForOneTick, PassValuesForOneTick};
use crate::iceoryx2::{
    FRAME_PROGRAM_DELTA_ARENA_BYTES, FrameProgramArenaValue, FrameProgramDrawCounts,
    FrameProgramGroupCount, FrameProgramViewportScissor,
};

fn a_value(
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
        kind,
        size,
    }
}

fn shade_uniform_buffer() -> PerFrameValueKind {
    PerFrameValueKind::UniformBuffer {
        name: "shade".to_string(),
        binding: 3,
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
                28,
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
        vec![(0, 0, 20), (0, 32, 12), (2, 48, 64), (2, 112, 28)]
    );
    assert_eq!(
        layout
            .selectors
            .iter()
            .map(|selector| (selector.name.as_str(), selector.offset, selector.candidates))
            .collect::<Vec<_>>(),
        vec![("bloom_source", 140, 2), ("card", 141, 3)]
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
                28,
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
                28,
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
