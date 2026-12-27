// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A delta is refused, before anything of its program changes, for a layout
//! other than its program's, a flag no delta has, a beat tick without its
//! flag, and a viewport or scissor its draw cannot take; a viewport and
//! scissor a draw cannot take are refused as the program is declared too.

use super::retained_frame_program_under_test::{
    GREEN, HelperDeclaringPrograms, MAGENTA_RGBA, RED, RED_RGBA, a_delta_of, a_draw, a_draw_pass,
    a_drawn_sampled_and_copied_shape, a_fixed_square, a_program, a_registered_texture, a_surface,
    of_the_extent, refusal_of, taking_its_color_per_frame, with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDrawPass, EscalateRequestDrawPassScissor, EscalateRequestDrawPassViewport,
    EscalateRequestExtent, EscalateRequestFrameProgramResource,
    EscalateRequestFrameProgramSelector, EscalateRequestSelectedBinding,
    EscalateRequestSelectorChooses, EscalateRequestTextureHeldByTheEngine, PerFrameValueNumber,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseFrameProgramSlotKind,
};
use crate::iceoryx2::{
    FrameProgramArenaValue, FrameProgramDelta, FrameProgramTickOutcome, FrameProgramTickRefusal,
    FrameProgramViewportScissor,
};

const SIDE: u32 = 64;

/// Assert `delta` is refused for `refusal`, naming `pass` where it names one,
/// with the engine's time reading it.
#[track_caller]
fn assert_refused_for(
    helper: &HelperDeclaringPrograms,
    delta: &FrameProgramDelta,
    refusal: FrameProgramTickRefusal,
    pass: Option<u32>,
    why: &str,
) {
    let answered = helper.tick(delta);
    assert_eq!(
        answered.outcome(),
        Some(FrameProgramTickOutcome::Refused),
        "{why}"
    );
    assert_eq!(refusal_of(&answered), Some(refusal), "{why}");
    // Windows' clock steps by 100 ns, which a short read fits in.
    assert!(
        cfg!(windows) || answered.decode_ns > 0,
        "a delta refused as it is read says how long the engine read it: {why}"
    );
    if let Some(pass) = pass {
        assert_eq!(answered.refused_pass, pass, "{why}");
    }
}

/// A delta naming a layout version or arena other than its program's
/// layout, a flag no delta has, or a beat tick without its flag, is refused as
/// not the program's layout, and runs nothing; the program's own layout then
/// runs.
///
/// Red with the flags unread: the delta naming one no delta has runs.
#[test]
fn a_delta_of_another_layout_or_naming_a_flag_unknown_or_missing_is_refused() {
    let helper = HelperDeclaringPrograms::of_the_node("layout_node");
    let _target = a_registered_texture(&helper.sandbox, "layout-target", SIDE);
    let kept = helper.declare_ok(a_program(
        "layout",
        vec![a_surface("layout-target")],
        vec![a_draw_pass(taking_its_color_per_frame(a_draw(
            &helper.paint,
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        )))],
        Vec::new(),
    ));
    let a_red_delta = |tick: u64| {
        let mut delta = a_delta_of(&kept, tick);
        with_the_color(&mut delta, &kept, 0, RED);
        delta
    };
    type Spoil = fn(&mut FrameProgramDelta);
    let spoiled: [(Spoil, &str); 5] = [
        (|delta| delta.layout_version += 1, "another layout version"),
        (
            |delta| delta.arena_bytes_used += 1,
            "an arena longer than the layout's",
        ),
        (|delta| delta.flags |= 1 << 1, "a flag no delta has"),
        (
            |delta| {
                delta.flags = 0;
                delta.beat_tick_index = 1;
            },
            "a beat tick named without its flag",
        ),
        (
            |delta| delta.imported[3].ready_or_previous = 2,
            "an imported slot neither read as named nor ready-or-previous",
        ),
    ];
    for (tick, (spoil, why)) in (1..).zip(spoiled) {
        let mut delta = a_red_delta(tick);
        spoil(&mut delta);
        assert_refused_for(
            &helper,
            &delta,
            FrameProgramTickRefusal::LayoutNotTheProgramsLayout,
            None,
            why,
        );
    }
    helper.tick_ran(&a_red_delta(10));
    helper.assert_every_pixel_of_is("layout-target", RED_RGBA, "the program's own layout runs");
}

/// `draw` taking its viewport and scissor per frame, declared over the whole
/// of a `SIDE`² render area.
fn taking_its_viewport_and_scissor_per_frame(
    mut draw: EscalateRequestDrawPass,
) -> EscalateRequestDrawPass {
    draw.viewport = Some(EscalateRequestDrawPassViewport {
        x: 0.0,
        y: 0.0,
        width: SIDE as f32,
        height: SIDE as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    });
    draw.scissor = Some(EscalateRequestDrawPassScissor {
        x: 0,
        y: 0,
        width: SIDE,
        height: SIDE,
    });
    draw.slots.viewport_scissor = Some(PerFrameValueNumber(1));
    draw
}

/// The viewport over the whole `SIDE`² render area and the scissor
/// `(x, y, width, height)`.
fn the_whole_viewport_and_the_scissor(
    (x, y, width, height): (i32, i32, u32, u32),
) -> FrameProgramViewportScissor {
    FrameProgramViewportScissor {
        viewport_x: 0.0,
        viewport_y: 0.0,
        viewport_width: SIDE as f32,
        viewport_height: SIDE as f32,
        viewport_min_depth: 0.0,
        viewport_max_depth: 1.0,
        scissor_x: x,
        scissor_y: y,
        scissor_width: width,
        scissor_height: height,
    }
}

/// Put `value` in the arena of `delta` as the viewport and scissor of pass
/// 0, where `retained`'s layout lays it out.
fn with_the_viewport_and_scissor(
    delta: &mut FrameProgramDelta,
    retained: &EscalateResponseFrameProgramRetained,
    value: FrameProgramViewportScissor,
) {
    let slot = retained
        .slots
        .iter()
        .find(|slot| slot.kind == EscalateResponseFrameProgramSlotKind::ViewportScissor)
        .unwrap_or_else(|| panic!("pass 0 takes its viewport and scissor: {retained:?}"));
    assert!(value.write_into_the_arena(&mut delta.arena, slot.offset as usize));
}

/// A draw's per-frame viewport and scissor are checked against its render
/// area each tick: a viewport not finite, holding no pixel or of a depth
/// outside [0, 1], and a scissor before the render area or past it, are
/// each refused naming the pass, and run nothing; a scissor over the left
/// half draws only there. A viewport and scissor declared past the render
/// area, or a per-frame slot on a draw whose render area follows the
/// extent, are refused as the program is declared.
///
/// Red with the per-frame viewport and scissor unchecked: the scissor past
/// the render area is recorded, which the device refuses.
#[test]
fn a_viewport_or_scissor_a_draw_cannot_take_is_refused_at_declare_and_per_tick() {
    let helper = HelperDeclaringPrograms::of_the_node("viewport_node");
    let _target = a_registered_texture(&helper.sandbox, "viewport-target", SIDE);
    let painting = |draw: EscalateRequestDrawPass| {
        a_program(
            "viewport",
            vec![a_surface("viewport-target")],
            vec![a_draw_pass(draw)],
            Vec::new(),
        )
    };
    let mut past_the_render_area = taking_its_viewport_and_scissor_per_frame(a_draw(
        &helper.paint,
        0,
        None,
        Some(RED),
        a_fixed_square(SIDE),
    ));
    if let Some(scissor) = past_the_render_area.scissor.as_mut() {
        scissor.x = 1;
    }
    let refusal = helper
        .declare(painting(past_the_render_area))
        .expect_err("a declared scissor past the render area is refused");
    assert!(
        refusal.contains("ends past the 64x64 render area"),
        "{refusal}"
    );
    let mut following = a_program(
        "viewport",
        vec![EscalateRequestFrameProgramResource::Transient(
            EscalateRequestTextureHeldByTheEngine {
                name: "viewport-scratch".to_string(),
                shape: a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            },
        )],
        vec![a_draw_pass(taking_its_viewport_and_scissor_per_frame(
            a_draw(&helper.paint, 0, None, Some(RED), of_the_extent(0)),
        ))],
        Vec::new(),
    );
    following.extent = Some(EscalateRequestExtent {
        width: SIDE,
        height: SIDE,
    });
    let refusal = helper
        .declare(following)
        .expect_err("a per-frame viewport on an extent-following render area is refused");
    assert!(refusal.contains("render area follows"), "{refusal}");

    let kept = helper.declare_ok(painting(taking_its_viewport_and_scissor_per_frame(a_draw(
        &helper.paint,
        0,
        None,
        Some(RED),
        a_fixed_square(SIDE),
    ))));
    let half = SIDE / 2;
    let refused: [(FrameProgramViewportScissor, &str); 6] = [
        (
            FrameProgramViewportScissor {
                viewport_width: 0.0,
                ..the_whole_viewport_and_the_scissor((0, 0, SIDE, SIDE))
            },
            "a viewport holding no pixel",
        ),
        (
            FrameProgramViewportScissor {
                viewport_x: f32::NAN,
                ..the_whole_viewport_and_the_scissor((0, 0, SIDE, SIDE))
            },
            "a viewport not finite",
        ),
        (
            FrameProgramViewportScissor {
                viewport_max_depth: 1.5,
                ..the_whole_viewport_and_the_scissor((0, 0, SIDE, SIDE))
            },
            "a depth past 1",
        ),
        (
            the_whole_viewport_and_the_scissor((-1, 0, half, SIDE)),
            "a scissor before the render area",
        ),
        (
            the_whole_viewport_and_the_scissor((half as i32 + 1, 0, half, SIDE)),
            "a scissor past the render area",
        ),
        (
            the_whole_viewport_and_the_scissor((0, 0, 0, SIDE)),
            "a scissor holding no pixel",
        ),
    ];
    for (tick, (value, why)) in (1..).zip(refused) {
        let mut delta = a_delta_of(&kept, tick);
        with_the_viewport_and_scissor(&mut delta, &kept, value);
        assert_refused_for(
            &helper,
            &delta,
            FrameProgramTickRefusal::ViewportOrScissorRefused,
            Some(0),
            why,
        );
    }
    let mut left_half = a_delta_of(&kept, 10);
    with_the_viewport_and_scissor(
        &mut left_half,
        &kept,
        the_whole_viewport_and_the_scissor((0, 0, half, SIDE)),
    );
    helper.tick_ran(&left_half);
    let pixels = helper.pixels_of("viewport-target");
    for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let column = pixel_index as u32 % SIDE;
        let expected = if column < half {
            RED_RGBA
        } else {
            TRANSPARENT_BLACK_RGBA
        };
        assert_eq!(
            *pixel, expected,
            "pixel {pixel_index} of the target is drawn only where the scissor lets it"
        );
    }
}

/// A delta refused after naming a new extent leaves the program following
/// the extent it followed: the refusals run before the extent is followed.
///
/// Red with the extent followed before the selector's choice is checked: the
/// refused delta leaves the program following its 32² extent.
#[test]
fn a_refused_delta_leaves_the_program_as_it_was() {
    let helper = HelperDeclaringPrograms::of_the_node("refused_delta_node");
    let _seen = a_registered_texture(&helper.sandbox, "refused-delta-seen", SIDE);
    let mut request = a_program(
        "refused delta",
        vec![
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: "refused-delta-scratch".to_string(),
                shape: a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            }),
            a_surface("refused-delta-seen"),
        ],
        vec![
            a_draw_pass(a_draw(
                &helper.paint,
                0,
                None,
                Some(GREEN),
                of_the_extent(0),
            )),
            a_draw_pass(a_draw(
                &helper.invert,
                1,
                Some(0),
                None,
                a_fixed_square(SIDE),
            )),
        ],
        vec![EscalateRequestFrameProgramSelector {
            name: "source".to_string(),
            pass: 1,
            chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
                name: "source_image".to_string(),
                element: 0,
            }),
            candidates: vec![0],
        }],
    );
    request.extent = Some(EscalateRequestExtent {
        width: SIDE,
        height: SIDE,
    });
    let kept = helper.declare_ok(request);
    let at_the_extent = |tick: u64, side: u32, choice: u8| {
        let mut delta = a_delta_of(&kept, tick);
        delta.extent = [side, side];
        let offset = kept.selectors[0].offset as usize;
        delta.arena[offset] = choice;
        delta
    };
    let followed = || {
        helper
            .registry
            .frame_programs_of_the_helper()
            .extent_followed_by(kept.program_id)
    };
    let the_extent = |side: u32| {
        Some(EscalateRequestExtent {
            width: side,
            height: side,
        })
    };

    helper.tick_ran(&at_the_extent(1, SIDE, 0));
    helper.assert_every_pixel_of_is("refused-delta-seen", MAGENTA_RGBA, "the green, inverted");
    assert_eq!(followed(), the_extent(SIDE));

    assert_refused_for(
        &helper,
        &at_the_extent(2, SIDE / 2, 1),
        FrameProgramTickRefusal::SelectorChoicePastItsCandidates,
        None,
        "a choice past the selector's one candidate",
    );
    assert_eq!(
        followed(),
        the_extent(SIDE),
        "the refused delta's extent is not followed"
    );

    helper.tick_ran(&at_the_extent(3, SIDE, 0));
    helper.assert_every_pixel_of_is(
        "refused-delta-seen",
        MAGENTA_RGBA,
        "the program runs on at the extent it followed",
    );
}
