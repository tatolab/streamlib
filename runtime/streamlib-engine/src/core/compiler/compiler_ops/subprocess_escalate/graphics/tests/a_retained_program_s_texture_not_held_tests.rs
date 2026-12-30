// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tick whose transient the engine cannot hold is refused naming that
//! resource, so a helper can tell which texture of its program the GPU
//! refused, and leaves what the last accepted tick held; the next tick holds
//! it and runs. A tick that ran carries how long its delta took to read, and
//! once its submission completes an answer carries the GPU's time on the whole
//! tick beside each pass's.

use super::a_retained_program_s_batches_tests::read_until_no_list_runs;
use super::retained_frame_program_under_test::{
    GREEN, HelperDeclaringPrograms, MAGENTA_RGBA, a_delta_of, a_draw, a_draw_pass,
    a_drawn_sampled_and_copied_shape, a_fixed_square, a_program, a_registered_texture, a_surface,
    of_the_extent, refusal_of,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestExtent, EscalateRequestFrameProgramResource,
    EscalateRequestTextureHeldByTheEngine,
};
use crate::core::context::{HeldForThePassListsAs, OneOffAcquisitionShape};
use crate::core::rhi::{TextureFormat, TextureUsages};
use crate::iceoryx2::{
    FRAME_PROGRAM_ANSWER_NAMES_NONE, FrameProgramTickOutcome, FrameProgramTickRefusal,
};

const SIDE: u32 = 64;

/// A program painting green into the transient `scratch`, resource 1, and
/// inverting it into the registered texture `seen`, resource 0.
fn a_program_painting_through_a_transient(
    helper: &HelperDeclaringPrograms,
    name: &str,
    seen: &str,
    scratch: &str,
) -> EscalateRequestDeclareFrameProgram {
    let mut request = a_program(
        name,
        vec![
            a_surface(seen),
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: scratch.to_string(),
                shape: a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            }),
        ],
        vec![
            a_draw_pass(a_draw(
                &helper.paint,
                1,
                None,
                Some(GREEN),
                of_the_extent(0),
            )),
            a_draw_pass(a_draw(
                &helper.invert,
                0,
                Some(1),
                None,
                a_fixed_square(SIDE),
            )),
        ],
        Vec::new(),
    );
    request.extent = Some(EscalateRequestExtent {
        width: SIDE,
        height: SIDE,
    });
    request
}

/// The engine failing to hold a program's transient refuses the tick as a
/// resource not held, naming the transient's place among the program's
/// resources and no pass, and runs nothing; the next tick holds it and runs.
///
/// Red with a resource's hold refused as any run is: the tick is refused as
/// a run refused, naming no resource.
#[test]
fn a_transient_the_engine_cannot_hold_refuses_its_tick_naming_the_resource() {
    let helper = HelperDeclaringPrograms::of_the_node("texture_not_held_node");
    let _seen = a_registered_texture(&helper.sandbox, "not-held-seen", SIDE);
    let kept = helper.declare_ok(a_program_painting_through_a_transient(
        &helper,
        "texture not held",
        "not-held-seen",
        "not-held-scratch",
    ));
    let at_the_extent = |tick: u64| {
        let mut delta = a_delta_of(&kept, tick);
        delta.extent = [SIDE, SIDE];
        delta
    };

    helper
        .registry
        .fail_the_next_escalate_holding_textures_for_the_pass_lists_once_they_are_held();
    let refused = helper.tick(&at_the_extent(1));
    assert_eq!(refused.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        refusal_of(&refused),
        Some(FrameProgramTickRefusal::ResourceNotHeld)
    );
    assert_eq!(
        (refused.refused_subject, refused.refused_pass),
        (1, FRAME_PROGRAM_ANSWER_NAMES_NONE),
        "the transient is resource 1, and no pass refused the tick"
    );

    helper.tick_ran(&at_the_extent(2));
    helper.assert_every_pixel_of_is(
        "not-held-seen",
        MAGENTA_RGBA,
        "the next tick holds the transient and draws through it",
    );
}

/// A tick refused for a texture the engine cannot hold leaves the program as
/// the last accepted tick left it: on a resize it cannot hold, every name it
/// resized, the refused one included, holds its texture at the last accepted
/// extent again and none at the new one, and the next tick at the new extent
/// allocates both and runs; on the first tick of a program declared again,
/// the names it held for the first time hold nothing. The program paints both
/// transients before it reads the first, so neither draws through the other's
/// texture. The test's hook fails the escalate once it holds the replacement,
/// as a failed device wait does.
///
/// Red with what a refused resize allocated let go of along with what the
/// names held before: the first transient holds nothing, at either extent.
#[test]
fn a_tick_refused_for_a_texture_not_held_leaves_what_the_last_accepted_tick_held() {
    let helper = HelperDeclaringPrograms::of_the_node("rolled_back_node");
    let _seen = a_registered_texture(&helper.sandbox, "rolled-back-seen", SIDE);
    let mut request = a_program_painting_through_a_transient(
        &helper,
        "rolled back",
        "rolled-back-seen",
        "rolled-back-first",
    );
    request
        .resources
        .push(EscalateRequestFrameProgramResource::Transient(
            EscalateRequestTextureHeldByTheEngine {
                name: "rolled-back-second".to_string(),
                shape: a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            },
        ));
    request.passes.insert(
        1,
        a_draw_pass(a_draw(
            &helper.paint,
            2,
            None,
            Some(GREEN),
            of_the_extent(0),
        )),
    );
    let kept = helper.declare_ok(request);
    let at_the_extent = |tick: u64, side: u32| {
        let mut delta = a_delta_of(&kept, tick);
        delta.extent = [side, side];
        delta
    };
    let held = |name: &str| {
        helper
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .holds_textures_for_its_pass_lists_under(name)
    };
    let held_at = |name: &str, side: u32| {
        helper
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .already_held_for_its_pass_lists(
                name,
                HeldForThePassListsAs::TransientOfTheProject,
                &OneOffAcquisitionShape::TextureHeldForThePassLists {
                    width: side,
                    height: side,
                    format: TextureFormat::Rgba8Unorm,
                    usage: TextureUsages::RENDER_ATTACHMENT
                        | TextureUsages::TEXTURE_BINDING
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                },
            )
            .is_some()
    };
    helper.tick_ran(&at_the_extent(1, SIDE));
    assert!(
        held_at("rolled-back-first", SIDE) && held_at("rolled-back-second", SIDE),
        "the accepted tick holds both transients at its extent"
    );

    helper
        .registry
        .fail_the_escalate_holding_textures_for_the_pass_lists_once_they_are_held(2);
    let refused = helper.tick(&at_the_extent(2, SIDE / 2));
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (Some(FrameProgramTickRefusal::ResourceNotHeld), 2),
        "the second transient, resource 2, is not held"
    );
    for name in ["rolled-back-first", "rolled-back-second"] {
        assert!(
            held_at(name, SIDE) && !held_at(name, SIDE / 2),
            "{name}, resized by the refused tick, holds its texture at the last accepted extent \
             and none at the new one"
        );
    }

    helper.tick_ran(&at_the_extent(3, SIDE / 2));
    assert!(held("rolled-back-first") && held("rolled-back-second"));

    let mut declared_again = a_program_painting_through_a_transient(
        &helper,
        "rolled back",
        "rolled-back-seen",
        "rolled-back-third",
    );
    declared_again
        .resources
        .push(EscalateRequestFrameProgramResource::Transient(
            EscalateRequestTextureHeldByTheEngine {
                name: "rolled-back-fourth".to_string(),
                shape: a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            },
        ));
    declared_again.passes.insert(
        1,
        a_draw_pass(a_draw(
            &helper.paint,
            2,
            None,
            Some(GREEN),
            of_the_extent(0),
        )),
    );
    let kept_again = helper.declare_ok(declared_again);
    let mut first_of_the_new = a_delta_of(&kept_again, 4);
    first_of_the_new.extent = [SIDE / 2, SIDE / 2];
    helper
        .registry
        .fail_the_escalate_holding_textures_for_the_pass_lists_once_they_are_held(2);
    let refused_new = helper.tick(&first_of_the_new);
    assert_eq!(
        refusal_of(&refused_new),
        Some(FrameProgramTickRefusal::ResourceNotHeld)
    );
    assert!(
        !held("rolled-back-third") && !held("rolled-back-fourth"),
        "the names the refused tick held for the first time hold nothing"
    );
}

/// A tick that ran says how long the engine took reading its delta; once its
/// submission completed, an answer carries the GPU's time on each pass it ran
/// and on the whole tick, the whole tick's in the entry naming the sentinel
/// pass.
///
/// Red with only each pass's time carried: no entry names the whole tick;
/// and, on a queue writing timestamps, with no time carried at all.
#[test]
fn an_answer_carries_the_gpu_time_of_a_whole_tick_beside_each_pass() {
    let helper = HelperDeclaringPrograms::of_the_node("whole_tick_node");
    let _seen = a_registered_texture(&helper.sandbox, "whole-tick-seen", SIDE);
    let kept = helper.declare_ok(a_program_painting_through_a_transient(
        &helper,
        "whole tick",
        "whole-tick-seen",
        "whole-tick-scratch",
    ));
    let at_the_extent = |tick: u64| {
        let mut delta = a_delta_of(&kept, tick);
        delta.extent = [SIDE, SIDE];
        delta
    };

    let first = helper.tick_ran(&at_the_extent(1));
    assert!(first.decode_ns > 0, "the engine timed reading the delta");
    // A tick the engine waited on carries its own times; one handed off at
    // its submit has them carried by a later answer.
    let mut carried = first.gpu_times_carried().to_vec();
    for tick in 2..=4 {
        if carried.iter().any(|time| time.tick == 1) {
            break;
        }
        read_until_no_list_runs(&helper);
        carried.extend_from_slice(helper.tick_ran(&at_the_extent(tick)).gpu_times_carried());
    }

    let of_the_first: Vec<_> = carried.iter().filter(|time| time.tick == 1).collect();
    let passes: Vec<u16> = of_the_first
        .iter()
        .filter(|time| !time.is_of_the_whole_tick())
        .map(|time| time.pass)
        .collect();
    let whole: Vec<_> = of_the_first
        .iter()
        .filter(|time| time.is_of_the_whole_tick())
        .collect();
    let the_queue_writes_timestamps = helper
        .sandbox
        .host_inner()
        .create_command_recorder("whole tick timing support")
        .and_then(|mut recorder| recorder.time_each_recording_on_the_gpu(1))
        .expect("whether the queue writes timestamps");
    if !the_queue_writes_timestamps {
        // A queue writing no timestamps times neither a pass nor a tick.
        assert!(
            passes.is_empty() && whole.is_empty(),
            "a queue writing no timestamps times nothing"
        );
        return;
    }
    assert_eq!(passes, vec![0, 1], "each pass of the first tick is timed");
    assert_eq!(
        whole.len(),
        1,
        "the first tick's whole submission is timed once"
    );
    assert!(whole[0].gpu_ns > 0);
}
