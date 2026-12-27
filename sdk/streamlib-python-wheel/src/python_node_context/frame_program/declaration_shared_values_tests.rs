// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A per-frame value several passes take is named on the wire by one
//! number for all of them, which the engine lays out once; a value whose
//! passes declare it with bytes of their own is named once for each of
//! those bytes; and a frame setting it writes the one place every pass
//! reads.

use streamlib::sdk::iceoryx2::FrameProgramTickOutcome;

use super::PlaceInTheArena;
use super::declaration::{SlotOfAPass, SlotTakenByAPass};
use super::layout::{RetainedDeclarationReplied, SlotLaidOut, lay_out_the_arena};
use super::tests::{StandInEngine, run_against_a_stand_in_parent, words_at};

/// Three draws taking one value of bytes as their push constants, the third
/// also as its uniform buffer, and one value of draw counts, which the
/// first two declare with three vertices and the third with six; the reply
/// lays the bytes out once and the counts once for each vertex count.
const DECLARE_THREE_DRAWS_SHARING_THEIR_VALUES: &str = r#"
replies.append(retained(
    epoch=1,
    arena_bytes=100,
    slots=[
        slot(0, "push_constants", 0, 16),
        slot(0, "draw_counts", 16, 36),
        slot(1, "push_constants", 0, 16),
        slot(1, "draw_counts", 16, 36),
        slot(2, "push_constants", 0, 16),
        slot(2, "uniform_buffer", 0, 16, uniform_buffer="values"),
        slot(2, "draw_counts", 64, 36),
    ],
))
with program.declare() as declaration:
    shared = declaration.per_frame_bytes("shared", bytes(range(16)))
    counts = declaration.per_frame_draw_counts("counts")
    for vertex_count in (3, 3, 6):
        declaration.draw(
            lit,
            bindings={"source_image": "surface-a", "values": shared if vertex_count == 6 else bytes(16)},
            color_targets=["target"],
            extent=(64, 32),
            vertex_count=vertex_count,
            push_constants=shared,
            draw_counts=counts,
        )
"#;

/// Every pass taking one value names one number for it, whatever it takes
/// it as, and a value of draw counts its draws declare with other counts is
/// named once for each; a frame writes the shared bytes at their one place
/// and the counts it sets at each place, over each place's own counts.
///
/// Red with each slot named `true` rather than by its value's number: the
/// engine cannot tell a value three passes share from three of their own.
#[test]
fn a_value_several_passes_take_is_named_by_one_number_and_written_at_its_one_place() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_THREE_DRAWS_SHARING_THEIR_VALUES}
slots = [draw["slots"] for draw in sent[-1]["passes"]]
assert slots == [
    {{"push_constants": 0, "draw_counts": 1}},
    {{"push_constants": 0, "draw_counts": 1}},
    {{"push_constants": 0, "uniform_buffers": [{{"name": "values", "per_frame_value_number": 0}}], "draw_counts": 2}},
], slots

with program.frame() as frame:
    frame.set(shared, bytes([7] * 16))
    frame.set_draw_counts(counts, instance_count=5)
"#
        ),
    );

    let delta = engine.next_delta();
    assert_eq!(delta.arena_bytes_used, 100);
    assert_eq!(
        &delta.arena[0..16],
        &[7u8; 16],
        "the bytes every draw reads"
    );
    assert_eq!(
        words_at(&delta, 16, 9),
        vec![3, 0, 0, 0, 0, 5, 0, 0, 0],
        "the counts the first two draws read"
    );
    assert_eq!(
        words_at(&delta, 64, 9),
        vec![6, 0, 0, 0, 0, 5, 0, 0, 0],
        "the third draw's counts, its own six vertices kept"
    );
}

/// A value the reply lays out at one offset for several passes has one
/// place, so a frame writes it once.
///
/// Red with a place kept for each pass: the value has three places, all at
/// byte 0, and a frame writes its bytes three times.
#[test]
fn a_value_laid_out_once_for_several_passes_has_one_place() {
    let replied = RetainedDeclarationReplied {
        program_id: 1,
        epoch: 1,
        layout_version: 2,
        arena_bytes: 16,
        slots: (0..3)
            .map(|pass| SlotLaidOut {
                pass,
                slot: SlotOfAPass::PushConstants,
                offset: 0,
                size: 16,
            })
            .collect(),
        selectors: Vec::new(),
        histories: Vec::new(),
        imports: Vec::new(),
        channel: None,
    };
    let taken: Vec<SlotTakenByAPass> = (0..3)
        .map(|pass| SlotTakenByAPass {
            pass,
            slot: SlotOfAPass::PushConstants,
            declared_value_index: 0,
            initial: vec![1; 16],
            patched_at_offsets: Vec::new(),
        })
        .collect();

    let laid_out = lay_out_the_arena(&replied, &["shared".to_string()], &taken, &[])
        .expect("the reply lays out every slot");

    assert_eq!(
        laid_out.value_places,
        vec![vec![PlaceInTheArena {
            offset: 0,
            size: 16
        }]]
    );
    assert_eq!(laid_out.initial_arena, vec![1; 16]);
}

/// Two draws taking one value of bytes as their push constants and
/// another, of the same size, as their uniform buffer, the first draw
/// bringing both: each value is named by one number in both draws' slots,
/// the numbers the first draw named them by.
///
/// Red with the numbers built again from the order the passes recorded
/// their slots in: the second draw names the uniform buffer by the push
/// constants' number and the push constants by the uniform buffer's, so
/// the engine lays them out at one place.
#[test]
fn values_a_pass_brings_keep_the_numbers_it_named_them_by_in_later_passes() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(
    epoch=1,
    arena_bytes=32,
    slots=[
        slot(0, "push_constants", 0, 16),
        slot(0, "uniform_buffer", 16, 16, uniform_buffer="values"),
        slot(1, "push_constants", 0, 16),
        slot(1, "uniform_buffer", 16, 16, uniform_buffer="values"),
    ],
))
with program.declare() as declaration:
    pushed = declaration.per_frame_bytes("pushed", bytes([1] * 16))
    uniform = declaration.per_frame_bytes("uniform", bytes([2] * 16))
    for _ in range(2):
        declaration.draw(
            lit,
            bindings={"source_image": "surface-a", "values": uniform},
            color_targets=["target"],
            extent=(8, 8),
            vertex_count=3,
            push_constants=pushed,
        )
slots = [draw["slots"] for draw in sent[-1]["passes"]]
assert slots[0] == slots[1] == {
    "push_constants": 0,
    "uniform_buffers": [{"name": "values", "per_frame_value_number": 1}],
}, slots
"#,
    );
}
