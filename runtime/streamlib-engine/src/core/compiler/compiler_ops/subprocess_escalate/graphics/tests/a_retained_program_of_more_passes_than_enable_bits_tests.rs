// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained frame program holds as many passes as it declares: a delta's
//! enable bits number enable flags, which many passes share, not passes.
//! Only an enable bit past the ones a delta holds is refused.

use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, RED, RED_RGBA, a_copy, a_delta_of,
    a_draw, a_draw_pass, a_fixed_square, a_program, a_registered_texture, a_surface, enabled_by,
    paint_once,
};
use crate::iceoryx2::FrameProgramPassEnableBits;

const SIDE: u32 = 16;

/// The passes the program declares: past the enable bits a delta holds.
const PASSES: u32 = 200;

/// The enable flags the passes share, in turn.
const ENABLE_BITS_SHARED: u32 = 3;

/// The texture every copy of the program writes.
const TARGET: &str = "many-passes-target";

/// A retained program of 200 copies sharing 3 enable bits, copy `n` copying
/// the red, green or blue texture by `n % 3` into one target under bit
/// `n % 3`, is declared and runs: each tick leaves the target the color of
/// the last copy its enable bits run. A pass naming a 129th enable bit is
/// refused, naming the pass and the bit.
///
/// Red with the passes counted against the enable bits: the declaration is
/// refused for its 129th pass, though it names 3 enable bits.
#[test]
fn a_retained_program_of_more_passes_than_enable_bits_runs_and_a_129th_bit_is_refused() {
    let helper = HelperDeclaringPrograms::of_the_node("many_passes_node");
    let sources = ["many-passes-red", "many-passes-green", "many-passes-blue"];
    let surfaces: Vec<&str> = sources.iter().copied().chain([TARGET]).collect();
    let _textures: Vec<_> = surfaces
        .iter()
        .map(|surface_id| a_registered_texture(&helper.sandbox, surface_id, SIDE))
        .collect();
    for (source, color) in sources.iter().zip([RED, GREEN, BLUE]) {
        paint_once(&helper, a_surface(source), color, SIDE);
    }
    let target = sources.len() as u32;
    let kept = helper.declare_ok(a_program(
        "many passes",
        surfaces
            .iter()
            .map(|surface_id| a_surface(surface_id))
            .collect(),
        (0..PASSES)
            .map(|pass| {
                let shared_bit = pass % ENABLE_BITS_SHARED;
                a_copy(shared_bit, target, Some(shared_bit))
            })
            .collect(),
        Vec::new(),
    ));

    // The last copy runs under bit 199 % 3 = 1, the one before it under bit
    // 0 and the one before that under bit 2.
    for (tick, bits_on, expected) in [
        (1, &[0, 1, 2][..], GREEN_RGBA),
        (2, &[0, 2][..], RED_RGBA),
        (3, &[2][..], BLUE_RGBA),
        (4, &[1][..], GREEN_RGBA),
    ] {
        let mut delta = a_delta_of(&kept, tick);
        delta.pass_enabled = FrameProgramPassEnableBits::NONE;
        for bit in bits_on {
            delta.pass_enabled.enable(*bit);
        }
        helper.tick_ran(&delta);
        helper.assert_every_pixel_of_is(
            TARGET,
            expected,
            &format!("tick {tick} runs the copies of the enable bits {bits_on:?}"),
        );
    }

    let mut past_the_bits = a_draw(&helper.paint, 0, None, Some(RED), a_fixed_square(SIDE));
    past_the_bits.name = Some("past the bits".to_string());
    let refusal = helper
        .declare(a_program(
            "many passes",
            vec![a_surface(TARGET)],
            vec![a_draw_pass(enabled_by(
                past_the_bits,
                FrameProgramPassEnableBits::BITS,
            ))],
            Vec::new(),
        ))
        .expect_err("a pass naming a 129th enable bit is refused");
    assert!(
        refusal.contains(
            "pass `past the bits` names enable bit 128; a frame program's enable bits are below 128"
        ),
        "{refusal}"
    );
}
