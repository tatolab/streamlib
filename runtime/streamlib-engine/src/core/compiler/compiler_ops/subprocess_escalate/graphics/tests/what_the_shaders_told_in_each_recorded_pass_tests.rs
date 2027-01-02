// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The numbers the pixel shader of a pass tells, in a recording that asks for them.

use super::retained_frame_program_under_test::{
    a_draw, a_draw_pass, a_fixed_square, a_program, a_registered_texture, a_surface,
    recordings_and_the_helper_of,
};
use super::what_the_card_did_in_each_recorded_pass_tests::{
    NODE, a_recording_of_ticks, counts_and_tells_when,
};
use super::{every_pixel_of, register_from_slang, register_graphics_kernel_or_panic};
use crate::core::Result;
use crate::core::performance_recording::WhatARecordingIsOf;
use crate::core::performance_recording::tests::the_show;
use crate::vulkan::rhi::{hold_every_build, wait_until_none_is_building};

const SIDE: u32 = 64;
const TICKS: u64 = 2;

/// Tells how far across every pixel is, plainly and past a number two of which overflow 32 bits, and
/// how far down one of the top four rows.
const TELLS_WHERE_IT_IS_SLANG: &str = "\
float4 main(float4 at : SV_Position) : SV_Target {
    printf(\"tells across: %u\", uint(at.x));
    printf(\"tells large: %u\", 0xC0000000u + uint(at.x));
    if (at.y < 4.0) printf(\"tells down: %u\", uint(at.y));
    return float4(at.xy / 64.0, 0.0, 1.0);
}
";

/// What the shader of one pass told of a number: its name, in how many passes, how many times, the
/// average in thousandths and the most.
type WhatWasTold = (String, u64, u64, u64, u64);

/// What the shaders told in a recording of [`TICKS`] ticks of one draw over a whole picture, one
/// that `counts_shader_numbers`, and every pixel drawn; `None` where the card does not count. A
/// recording made before it, while nothing can be built, is not held up, and tells nothing.
fn what_was_told(counts_shader_numbers: bool) -> Option<(Result<Vec<WhatWasTold>>, Vec<u8>)> {
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let (recordings, helper, _project_clock) = recordings_and_the_helper_of(NODE, directory.path());
    let sandbox = &helper.sandbox;
    let writes_to_buffers = sandbox
        .host_inner()
        .device()
        .inner
        .pixels_write_to_buffers();
    if !counts_and_tells_when(&helper) || !writes_to_buffers {
        return None;
    }
    let picture = a_registered_texture(sandbox, "told-drawn", SIDE);
    let kernel = register_graphics_kernel_or_panic(
        sandbox,
        &helper.registry,
        register_from_slang("tells-where-it-is", TELLS_WHERE_IT_IS_SLANG),
    );
    let mut draw = a_draw(&kernel.handle_id, 0, None, None, a_fixed_square(SIDE));
    draw.name = Some("tells".to_owned());
    let kept = helper.declare_ok(a_program(
        "a draw that tells",
        vec![a_surface("told-drawn")],
        vec![a_draw_pass(draw)],
        Vec::new(),
    ));
    let a_recording_of = |ticks| {
        a_recording_of_ticks(
            &recordings,
            &helper,
            &kept,
            ticks,
            WhatARecordingIsOf {
                counts_graphics_work: true,
                counts_shader_numbers,
                ..the_show("show")
            },
        )
    };
    let totals_of = |recording_id: &str| {
        recordings.saved().unwrap().totals_of_shader_numbers(
            recording_id,
            Some("painter"),
            Some("tells"),
            None,
        )
    };
    let held = hold_every_build();
    let made_while_held = a_recording_of(1..=TICKS);
    if counts_shader_numbers {
        let told = totals_of(&made_while_held).expect("the recording asked for them");
        assert!(told.numbers.is_empty(), "nothing counts yet");
    }
    drop(held);
    wait_until_none_is_building();
    let told = totals_of(&a_recording_of(TICKS + 1..=2 * TICKS)).map(|answered| {
        let totals = answered.numbers.into_iter().map(|total| {
            (
                total.number,
                total.counted_in_passes,
                total.told,
                total.average_in_thousandths,
                total.most,
            )
        });
        totals.collect()
    });
    Some((told, every_pixel_of(sandbox, picture.texture(), SIDE)))
}

/// Fail-without-fix: build the pipeline that counts while a frame waits, drop what a sum carries, bind the next pass's numbers, count a number in the place of another, or let
/// what a shader tells change what it draws, and a total or a pixel differs.
#[test]
fn each_number_a_pixel_tells_is_added_up_and_the_picture_is_the_same() {
    let Some((told, drawn_telling)) = what_was_told(true) else {
        return;
    };
    let side = u64::from(SIDE);
    assert_eq!(
        told.expect("the recording asked for them"),
        [
            ("across".to_owned(), TICKS, TICKS * side * side, 31_500, 63),
            ("down".to_owned(), TICKS, TICKS * side * 4, 1_500, 3),
            (
                "large".to_owned(),
                TICKS,
                TICKS * side * side,
                0xC000_0000 * 1_000 + 31_500,
                0xC000_0000 + 63
            ),
        ]
    );

    let (told, drawn_silently) = what_was_told(false).expect("the card counts");
    let refusal = told.expect_err("a recording that did not ask for them");
    assert!(
        refusal.to_string().contains("count_shader_numbers"),
        "{refusal}"
    );
    assert!(
        drawn_telling == drawn_silently,
        "the same pixels either way"
    );
}
