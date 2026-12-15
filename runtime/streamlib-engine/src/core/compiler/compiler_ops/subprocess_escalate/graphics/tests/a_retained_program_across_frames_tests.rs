// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a retained frame program holds from one frame to the next: a
//! temporal history whose previous view reads its fallback until a frame
//! writes it and again when a delta resets it, textures sized by the extent
//! a delta names, and the textures a re-declaration no longer names let go
//! of as it is installed.

use super::retained_frame_program_under_test::{
    CYAN_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, MAGENTA_RGBA, RED, RED_RGBA, a_delta_of,
    a_draw, a_draw_pass, a_drawn_sampled_and_copied_shape, a_fixed_square, a_program,
    a_registered_texture, a_surface, of_the_extent, refusal_of, taking_its_color_per_frame,
    with_the_color,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyPass, EscalateRequestDeclareFrameProgram, EscalateRequestExtent,
    EscalateRequestFrameProgramResource, EscalateRequestHistoryView,
    EscalateRequestHistoryWhenNeverWritten, EscalateRequestPass,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureHeldByTheEngine,
    EscalateRequestTextureShapeDeclared,
};
use crate::iceoryx2::{
    FrameProgramPassEnableBits, FrameProgramTickOutcome, FrameProgramTickRefusal,
};

const SIDE: u32 = 64;

/// A view of the `SIDE`² rgba8 temporal history `trail`.
fn the_trail(view: EscalateRequestHistoryView) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::History(EscalateRequestTemporalHistoryView {
        name: "trail".to_string(),
        shape: EscalateRequestTextureShapeDeclared {
            extent_rule: a_fixed_square(SIDE),
            format: "rgba8_unorm".to_string(),
            usage: vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
            ],
        },
        view,
    })
}

/// The transient `name` held in `shape`.
fn a_transient(
    name: &str,
    shape: EscalateRequestTextureShapeDeclared,
) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
        name: name.to_string(),
        shape,
    })
}

/// A copy of the resource at `source` into the one at `destination`, run by
/// `enable_bit` where it names one.
fn a_copy(source: u32, destination: u32, enable_bit: Option<u32>) -> EscalateRequestPass {
    EscalateRequestPass::Copy(EscalateRequestCopyPass {
        name: None,
        source,
        destination,
        enable_bit,
    })
}

/// A retained program's never-written previous view reads its fallback,
/// cleared to red; once a tick wrote the current view, the next reads what
/// it wrote; a delta setting the history's reset bit has it read its
/// fallback again, and the tick after reads what the reset tick wrote.
///
/// Red with the reset bits unread: the reset tick reads the green the tick
/// before wrote, never its fallback.
#[test]
fn a_never_written_previous_view_reads_its_fallback_through_retention_and_a_history_reset() {
    let helper = HelperDeclaringPrograms::of_the_node("trail_node");
    let _seen = a_registered_texture(&helper.sandbox, "trail-seen", SIDE);
    let kept = helper.declare_ok(a_program(
        "trail",
        vec![
            the_trail(EscalateRequestHistoryView::Previous {
                when_never_written: Some(EscalateRequestHistoryWhenNeverWritten::Clear(
                    RED.to_vec(),
                )),
            }),
            the_trail(EscalateRequestHistoryView::Current),
            a_surface("trail-seen"),
        ],
        vec![
            a_draw_pass(a_draw(
                &helper.invert,
                2,
                Some(0),
                None,
                a_fixed_square(SIDE),
            )),
            a_draw_pass(a_draw(
                &helper.paint,
                1,
                None,
                Some(GREEN),
                a_fixed_square(SIDE),
            )),
        ],
        Vec::new(),
    ));
    assert_eq!(kept.histories, vec!["trail"]);

    for (tick, reset, expected, why) in [
        (
            1,
            false,
            CYAN_RGBA,
            "the never-written previous view reads its red fallback",
        ),
        (
            2,
            false,
            MAGENTA_RGBA,
            "the previous view reads the green tick 1 wrote",
        ),
        (3, true, CYAN_RGBA, "a reset history reads its fallback"),
        (
            4,
            false,
            MAGENTA_RGBA,
            "the tick after the reset reads what it wrote",
        ),
    ] {
        let mut delta = a_delta_of(&kept, tick);
        if reset {
            delta.history_reset = 1;
        }
        helper.tick_ran(&delta);
        helper.assert_every_pixel_of_is("trail-seen", expected, why);
    }
}

/// A program whose transient follows its extent reallocates the transient
/// at the extent a delta names, inside the tick and with no re-declaration:
/// a copy of it into a texture of the new extent runs, which a copy of one
/// extent into another is refused. A delta naming no extent is refused.
///
/// Red with the extent unread: the second tick's transient stays 64², and
/// its copy into the 32² texture is refused.
#[test]
fn an_extent_change_reallocates_extent_sized_transients_without_redeclaring() {
    let helper = HelperDeclaringPrograms::of_the_node("extent_node");
    let _wide = a_registered_texture(&helper.sandbox, "extent-wide", SIDE);
    let _narrow = a_registered_texture(&helper.sandbox, "extent-narrow", SIDE / 2);
    let mut request = a_program(
        "extent",
        vec![
            a_transient(
                "scratch",
                a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            ),
            a_surface("extent-wide"),
            a_surface("extent-narrow"),
        ],
        vec![
            a_draw_pass(taking_its_color_per_frame(a_draw(
                &helper.paint,
                0,
                None,
                Some(RED),
                of_the_extent(0),
            ))),
            a_copy(0, 1, Some(0)),
            a_copy(0, 2, Some(1)),
        ],
        Vec::new(),
    );
    request.extent = Some(EscalateRequestExtent {
        width: SIDE,
        height: SIDE,
    });
    let kept = helper.declare_ok(request);

    for (tick, side, copy_bit, color, surface_id, expected) in [
        (1, SIDE, 0, RED, "extent-wide", RED_RGBA),
        (2, SIDE / 2, 1, GREEN, "extent-narrow", GREEN_RGBA),
    ] {
        let mut delta = a_delta_of(&kept, tick);
        delta.extent = [side, side];
        delta.pass_enabled = FrameProgramPassEnableBits::NONE;
        delta.pass_enabled.enable(copy_bit);
        with_the_color(&mut delta, &kept, 0, color);
        let answered = helper.tick_ran(&delta);
        assert_eq!(
            answered.epoch, kept.epoch,
            "the tick runs the declared epoch"
        );
        helper.assert_every_pixel_of_is(
            surface_id,
            expected,
            &format!("tick {tick} draws its transient at {side}² and copies it whole"),
        );
    }

    let mut no_extent = a_delta_of(&kept, 3);
    with_the_color(&mut no_extent, &kept, 0, RED);
    let refused = helper.tick(&no_extent);
    assert_eq!(refused.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        refusal_of(&refused),
        Some(FrameProgramTickRefusal::ExtentRefused)
    );
}

/// The program drawing `color` per frame into the transient `transient`
/// of `side`² and copying it into the registered texture `target`.
fn a_fixed_painting_copied_into(
    helper: &HelperDeclaringPrograms,
    transient: &str,
    side: u32,
    target: &str,
) -> EscalateRequestDeclareFrameProgram {
    a_program(
        "resized",
        vec![
            a_transient(
                transient,
                a_drawn_sampled_and_copied_shape(a_fixed_square(side)),
            ),
            a_surface(target),
        ],
        vec![
            a_draw_pass(taking_its_color_per_frame(a_draw(
                &helper.paint,
                0,
                None,
                Some(RED),
                a_fixed_square(side),
            ))),
            a_copy(0, 1, None),
        ],
        Vec::new(),
    )
}

/// A program re-declared after a resize, its shapes fixed at the new size,
/// draws correctly from the first delta naming its new epoch, and the
/// transient its earlier declaration held under a name the new one does not
/// name is let go of as it is installed.
///
/// Red with the let-go reverted: the earlier transient stays held for the
/// helper's lists, counted against its one-offs, after no program names it.
#[test]
fn a_redeclare_after_a_resize_draws_correctly() {
    let helper = HelperDeclaringPrograms::of_the_node("resize_node");
    let _wide = a_registered_texture(&helper.sandbox, "resize-wide", SIDE);
    let _narrow = a_registered_texture(&helper.sandbox, "resize-narrow", SIDE / 2);
    let before = helper.declare_ok(a_fixed_painting_copied_into(
        &helper,
        "scratch",
        SIDE,
        "resize-wide",
    ));
    let mut first = a_delta_of(&before, 1);
    with_the_color(&mut first, &before, 0, RED);
    helper.tick_ran(&first);
    helper.assert_every_pixel_of_is("resize-wide", RED_RGBA, "the program before the resize");
    let held_under = |name: &str| {
        helper
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .holds_textures_for_its_pass_lists_under(name)
    };
    assert!(
        held_under("scratch"),
        "the first declaration's transient is held"
    );

    let after = helper.declare_ok(a_fixed_painting_copied_into(
        &helper,
        "scratch at half",
        SIDE / 2,
        "resize-narrow",
    ));
    assert_eq!((after.program_id, after.epoch), (before.program_id, 2));
    assert!(
        held_under("scratch"),
        "the earlier declaration's transient is held until the new one is installed"
    );
    let mut resized = a_delta_of(&after, 2);
    with_the_color(&mut resized, &after, 0, GREEN);
    helper.tick_ran(&resized);
    helper.assert_every_pixel_of_is("resize-narrow", GREEN_RGBA, "the re-declared program");
    assert!(
        !held_under("scratch"),
        "the transient no program names is let go of as the new declaration is installed"
    );
    assert!(held_under("scratch at half"));
}
