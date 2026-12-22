// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained frame program its helper declares over a kernel only another
//! helper has registered, and registers itself once the program runs: from
//! its next tick the program runs through the helper's own descriptor ring,
//! no longer through the one every helper without a registration shares.

use std::sync::Arc;

use super::a_retained_program_across_frames_tests::{
    a_blue_painting, register_the_blue_paint, release,
};
use super::retained_frame_program_under_test::{
    BLUE_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, RED, RED_RGBA, a_delta_of, a_draw,
    a_draw_pass, a_fixed_square, a_program, a_registered_texture, a_surface, refusal_of,
    taking_its_color_per_frame, with_the_color,
};
use crate::iceoryx2::{FrameProgramTickOutcome, FrameProgramTickRefusal};

const SIDE: u32 = 64;

/// A ring size no kernel a helper registers as it starts has, so only a test
/// registering it does.
const SLOTS: u32 = 5;

/// The shares of a helper's own kernel no program of it holds: the registry's
/// and the test's.
const SHARES_NO_PROGRAM_HOLDS: usize = 2;

/// Two helpers over one GPU, as two nodes of a project: the one whose program
/// is under test, and one registering its kernel first.
fn the_declaring_helper_and_another(
    declaring: &str,
    other: &str,
) -> (HelperDeclaringPrograms, HelperDeclaringPrograms) {
    let declaring = HelperDeclaringPrograms::of_the_node(declaring);
    let other = HelperDeclaringPrograms::of_the_node_over(other, declaring.sandbox.clone());
    (declaring, other)
}

/// A program drawing a kernel its helper registers only afterwards draws
/// through the helper's own kernel from its next tick, in the same epoch, and
/// so does the same declaration made again.
///
/// Red with the program keeping the kernel it was resolved with: nothing but
/// the registry holds the helper's own.
#[test]
fn a_draw_runs_through_the_helpers_own_ring_once_its_kernel_is_registered() {
    let (helper, other) = the_declaring_helper_and_another("draws_first_node", "registers_node");
    let kernel_id = other.a_paint_kernel_whose_ring_holds(SLOTS);
    let _target = a_registered_texture(&helper.sandbox, "declared-first-target", SIDE);
    let request = a_program(
        "declared first",
        vec![a_surface("declared-first-target")],
        vec![a_draw_pass(taking_its_color_per_frame(a_draw(
            &kernel_id,
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        )))],
        Vec::new(),
    );
    let kept = helper.declare_ok(request.clone());
    let mut delta = *a_delta_of(&kept, 1);
    with_the_color(&mut delta, &kept, 0, RED);
    helper.tick_ran(&delta);
    helper.assert_every_pixel_of_is("declared-first-target", RED_RGBA, "the shared kernel draws");
    assert!(
        helper
            .registry
            .the_helpers_own_graphics_kernel(&kernel_id)
            .is_none(),
        "the helper has not registered the kernel yet"
    );

    assert_eq!(
        helper.a_paint_kernel_whose_ring_holds(SLOTS),
        kernel_id,
        "one shader is one cached kernel"
    );
    let own = helper
        .registry
        .the_helpers_own_graphics_kernel(&kernel_id)
        .expect("the helper registered the kernel");
    let kept_again = helper.declare_ok(request);
    assert_eq!(
        (kept_again.program_id, kept_again.epoch),
        (kept.program_id, kept.epoch),
        "registering a kernel numbers no new epoch"
    );
    let mut delta = *a_delta_of(&kept, 2);
    with_the_color(&mut delta, &kept, 0, GREEN);
    helper.tick_ran(&delta);

    assert!(
        Arc::strong_count(&own) > SHARES_NO_PROGRAM_HOLDS,
        "the program draws through the ring helpers without a registration share"
    );
    helper.assert_every_pixel_of_is("declared-first-target", GREEN_RGBA, "its own kernel draws");
}

/// A program dispatching a kernel its helper registers only afterwards
/// dispatches through the helper's own kernel from its next tick, and runs no
/// more once the helper releases that registration, as any program does.
///
/// Red with the program keeping the kernel it was resolved with: nothing but
/// the registry holds the helper's own. Red with the registration not noted
/// as one the program was resolved against: the tick after its release runs.
#[test]
fn a_dispatch_runs_through_the_helpers_own_ring_once_its_kernel_is_registered() {
    let (helper, other) =
        the_declaring_helper_and_another("dispatches_first_node", "registers_compute_node");
    let kernel_id = register_the_blue_paint(&other);
    let (request, _painted) =
        a_blue_painting(&helper, "declared first", &kernel_id, "dispatched-first");
    let kept = helper.declare_ok(request);
    helper.tick_ran(&a_delta_of(&kept, 1));

    assert_eq!(register_the_blue_paint(&helper), kernel_id);
    let own = helper
        .registry
        .the_helpers_own_compute_kernel(&kernel_id)
        .expect("the helper registered the kernel");
    helper.tick_ran(&a_delta_of(&kept, 2));
    assert!(
        Arc::strong_count(&own) > SHARES_NO_PROGRAM_HOLDS,
        "the program dispatches through the sets helpers without a registration share"
    );
    helper.assert_every_pixel_of_is("dispatched-first", BLUE_RGBA, "its own kernel paints");

    release(&helper, &kernel_id);
    let invalidated = helper.tick(&a_delta_of(&kept, 3));
    assert_eq!(
        (
            invalidated.outcome(),
            refusal_of(&invalidated),
            invalidated.refused_pass
        ),
        (
            Some(FrameProgramTickOutcome::Invalidated),
            Some(FrameProgramTickRefusal::KernelReleased),
            0
        )
    );
}
