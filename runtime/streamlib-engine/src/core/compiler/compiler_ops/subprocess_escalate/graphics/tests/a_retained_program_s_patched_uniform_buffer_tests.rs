// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A uniform buffer of a retained frame program declared with its bytes
//! and a per-frame value written into it at offsets each frame: the value
//! reaches the draw at every offset, the rest of the buffer holds what it
//! was declared with, and a value that would not fit the buffer, or two
//! offsets one value would overlap at, are refused at declare.

use super::retained_frame_program_under_test::{
    GREEN, GREEN_RGBA, HelperDeclaringPrograms, a_delta_of, a_draw, a_draw_pass, a_fixed_square,
    a_program, a_registered_texture, a_surface,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestPerFrameUniformBuffer,
    EscalateRequestUniformBufferPatchedAt, PerFrameValueNumber,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseFrameProgramSlotKind,
};
use crate::iceoryx2::FrameProgramDelta;

const SIDE: u32 = 32;

/// White, as a color of every channel 1 is painted.
const WHITE_RGBA: [u8; 4] = [255, 255, 255, 255];

/// The program `name` painting green into the registered texture `target`,
/// its color's red and blue channels, at bytes `offsets`, one per-frame
/// float32 of `bytes` bytes.
fn green_with_a_value_patched_at(
    helper: &HelperDeclaringPrograms,
    name: &str,
    target: &str,
    offsets: Vec<u32>,
    bytes: u32,
) -> EscalateRequestDeclareFrameProgram {
    let mut draw = a_draw(&helper.paint, 0, None, Some(GREEN), a_fixed_square(SIDE));
    draw.slots.uniform_buffers = vec![EscalateRequestPerFrameUniformBuffer {
        name: "shade".to_string(),
        per_frame_value_number: PerFrameValueNumber(0),
        patched_at_offsets: Some(EscalateRequestUniformBufferPatchedAt { offsets, bytes }),
    }];
    a_program(
        name,
        vec![a_surface(target)],
        vec![a_draw_pass(draw)],
        Vec::new(),
    )
}

/// Put `channel` in the arena of `delta` where `retained` lays out the value
/// patched into `shade`.
fn with_the_channel(
    delta: &mut FrameProgramDelta,
    retained: &EscalateResponseFrameProgramRetained,
    channel: f32,
) {
    let slot = retained
        .slots
        .iter()
        .find(|slot| {
            slot.kind == EscalateResponseFrameProgramSlotKind::UniformBuffer
                && slot.uniform_buffer.as_deref() == Some("shade")
        })
        .unwrap_or_else(|| panic!("the draw takes a value into `shade`: {retained:?}"));
    assert_eq!(slot.size, 4, "the value is its float32 alone");
    let offset = slot.offset as usize;
    delta.arena[offset..offset + 4].copy_from_slice(&channel.to_le_bytes());
}

/// The value a delta's arena holds is written into the declared color at
/// both offsets, its red and its blue, and the green and alpha it does not
/// reach hold the declared bytes: 1 paints white, 0 paints the declared
/// green.
///
/// Red with the patch unwritten: every tick paints the declared green.
#[test]
fn a_value_patched_into_a_declared_uniform_buffer_reaches_the_draw_at_each_offset() {
    let helper = HelperDeclaringPrograms::of_the_node("patched_node");
    let _target = a_registered_texture(&helper.sandbox, "patched-target", SIDE);
    let kept = helper.declare_ok(green_with_a_value_patched_at(
        &helper,
        "patched",
        "patched-target",
        vec![0, 8],
        4,
    ));
    assert_eq!(
        kept.arena_bytes, 4,
        "the arena holds the value, not the buffer"
    );

    for (tick, channel, expected) in [(1, 1.0, WHITE_RGBA), (2, 0.0, GREEN_RGBA)] {
        let mut delta = a_delta_of(&kept, tick);
        with_the_channel(&mut delta, &kept, channel);
        helper.tick_ran(&delta);
        helper.assert_every_pixel_of_is(
            "patched-target",
            expected,
            &format!("tick {tick} writes {channel} into the red and the blue"),
        );
    }
}

/// A value that would end past the uniform buffer's declared bytes at one
/// of its offsets, and two offsets it would overlap at, are refused at
/// declare naming the buffer.
#[test]
fn a_patch_past_the_buffer_or_overlapping_itself_is_refused_at_declare() {
    let helper = HelperDeclaringPrograms::of_the_node("refused_patch_node");
    let _target = a_registered_texture(&helper.sandbox, "refused-patch-target", SIDE);

    let past = helper
        .declare(green_with_a_value_patched_at(
            &helper,
            "past",
            "refused-patch-target",
            vec![0, 12],
            8,
        ))
        .expect_err("a patch ending past the buffer is refused");
    assert!(
        past.contains(
            "the per-frame value patched into uniform buffer `shade` at byte 12 ends at byte 20, \
             past the 16 bytes it was declared with"
        ),
        "{past}"
    );

    let overlapping = helper
        .declare(green_with_a_value_patched_at(
            &helper,
            "overlapping",
            "refused-patch-target",
            vec![0, 4],
            8,
        ))
        .expect_err("a patch overlapping itself is refused");
    assert!(
        overlapping.contains(
            "the per-frame value patched into uniform buffer `shade` at bytes 0 and 4 overlaps \
             itself; it is 8 bytes"
        ),
        "{overlapping}"
    );
}

/// A value of no bytes, and one written at no offset, are refused at
/// declare naming the buffer, each for what it lacks.
#[test]
fn a_patch_of_no_bytes_is_refused_at_declare() {
    let helper = HelperDeclaringPrograms::of_the_node("empty_patch_node");
    let _target = a_registered_texture(&helper.sandbox, "empty-patch-target", SIDE);

    let no_bytes = helper
        .declare(green_with_a_value_patched_at(
            &helper,
            "no-bytes",
            "empty-patch-target",
            vec![0],
            0,
        ))
        .expect_err("a value of no bytes is refused");
    assert!(
        no_bytes.contains(
            "the per-frame value patched into uniform buffer `shade` is 0 bytes; it takes at \
             least one"
        ),
        "{no_bytes}"
    );
}

/// A value written at no offset is refused at declare naming the buffer.
#[test]
fn a_patch_at_no_offset_is_refused_at_declare() {
    let helper = HelperDeclaringPrograms::of_the_node("nowhere_patch_node");
    let _target = a_registered_texture(&helper.sandbox, "nowhere-patch-target", SIDE);

    let nowhere = helper
        .declare(green_with_a_value_patched_at(
            &helper,
            "nowhere",
            "nowhere-patch-target",
            Vec::new(),
            4,
        ))
        .expect_err("a value written nowhere is refused");
    assert!(
        nowhere.contains(
            "the per-frame value patched into uniform buffer `shade` is written at no offset; it \
             takes at least one"
        ),
        "{nowhere}"
    );
}
