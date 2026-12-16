// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tick at a new extent that is refused or dropped after its resources
//! were resolved leaves the program's histories as the last accepted tick
//! left them: the next accepted tick at the accepted extent reads the
//! history it wrote, not the fallback of a history never written. A tick
//! that fails once submitted keeps the extent and histories it moved to,
//! and a one-shot list refused while a retained tick is in flight settles
//! only what it replaced itself.

use super::super::super::pass_lists::tick_test_hooks;
use super::a_retained_program_s_batches_tests::read_until_no_list_runs;
use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, RED, RED_RGBA, a_delta_of, a_draw,
    a_draw_pass, a_drawn_sampled_and_copied_shape, a_fixed_square, a_program, a_registered_texture,
    a_surface, an_imported_texture, enabled_by, of_the_extent, refusal_of,
    taking_its_color_per_frame, with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyPass, EscalateRequestExportedTexture, EscalateRequestExtent,
    EscalateRequestFrameProgramResource, EscalateRequestHistoryView,
    EscalateRequestHistoryWhenNeverWritten, EscalateRequestPass,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureHeldByTheEngine,
    EscalateRequestTextureShapeDeclared,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{
    FrameProgramDelta, FrameProgramPassEnableBits, FrameProgramTickOutcome, FrameProgramTickRefusal,
};

const SIDE: u32 = 64;

/// The enable bit of the copy of the trail's previous view into `seen`.
const COPY_THE_PREVIOUS_TRAIL: u32 = 0;
/// The enable bit of the pass sampling the imported camera.
const READ_THE_CAMERA: u32 = 1;
/// The enable bit of the copy of the trail's previous view into a texture
/// of half the side.
const COPY_THE_PREVIOUS_TRAIL_AT_HALF_THE_SIDE: u32 = 2;
/// The place of the pass painting the trail's current view.
const PAINT_THE_TRAIL: u32 = 1;

/// A view of the temporal history `trail` following the program's extent,
/// its previous view cleared to red where never written.
fn the_trail(view: EscalateRequestHistoryView) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::History(EscalateRequestTemporalHistoryView {
        name: "trail".to_string(),
        shape: a_drawn_sampled_and_copied_shape(of_the_extent(0)),
        view,
    })
}

/// The program `name` at `SIDE`²: resource 0 the trail's previous view,
/// copied into `seen` by [`COPY_THE_PREVIOUS_TRAIL`]; resource 1 its current
/// view, painted each frame; then `more_resources` from resource 3, and
/// `more_passes`.
fn a_trail_program(
    helper: &HelperDeclaringPrograms,
    name: &str,
    seen: &str,
    more_resources: Vec<EscalateRequestFrameProgramResource>,
    more_passes: Vec<EscalateRequestPass>,
) -> EscalateResponseFrameProgramRetained {
    let mut resources = vec![
        the_trail(EscalateRequestHistoryView::Previous {
            when_never_written: Some(EscalateRequestHistoryWhenNeverWritten::Clear(RED.to_vec())),
        }),
        the_trail(EscalateRequestHistoryView::Current),
        a_surface(seen),
    ];
    resources.extend(more_resources);
    let mut passes = vec![
        EscalateRequestPass::Copy(EscalateRequestCopyPass {
            name: Some("copy the previous trail".to_string()),
            source: 0,
            destination: 2,
            enable_bit: Some(COPY_THE_PREVIOUS_TRAIL),
        }),
        a_draw_pass(taking_its_color_per_frame(a_draw(
            &helper.paint,
            1,
            None,
            Some(GREEN),
            of_the_extent(0),
        ))),
    ];
    passes.extend(more_passes);
    let mut request = a_program(name, resources, passes, Vec::new());
    request.extent = Some(EscalateRequestExtent {
        width: SIDE,
        height: SIDE,
    });
    helper.declare_ok(request)
}

/// The delta of tick `tick` of `kept` at `side`², running only the passes
/// `enabled` names, painting the trail `color`.
fn a_trail_delta(
    kept: &EscalateResponseFrameProgramRetained,
    tick: u64,
    side: u32,
    enabled: &[u32],
    color: [f32; 4],
) -> Box<FrameProgramDelta> {
    let mut delta = a_delta_of(kept, tick);
    delta.extent = [side, side];
    delta.pass_enabled = FrameProgramPassEnableBits::NONE;
    for bit in enabled {
        delta.pass_enabled.enable(*bit);
    }
    with_the_color(&mut delta, kept, PAINT_THE_TRAIL, color);
    delta
}

/// A tick at a new extent refused for a pass reading an import it names no
/// frame for leaves the trail as the tick before wrote it: the next tick at
/// the accepted extent reads that tick's green, not the red fallback.
///
/// Red with what the tick replaced let go of as it resolves: the refused
/// tick reallocates the trail at its extent and lets the green go, and the
/// next tick reallocates it again, never written, reading red.
#[test]
fn a_tick_refused_for_reading_an_unnamed_import_keeps_the_accepted_histories() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "refused_trail",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "refused-trail-seen", SIDE);
    let kept = a_trail_program(
        &helper,
        "refused trail",
        "refused-trail-seen",
        vec![an_imported_texture("rgba8_unorm")],
        vec![a_draw_pass(enabled_by(
            a_draw(&helper.invert, 1, Some(3), None, of_the_extent(0)),
            READ_THE_CAMERA,
        ))],
    );

    helper.tick_ran(&a_trail_delta(
        &kept,
        1,
        SIDE,
        &[COPY_THE_PREVIOUS_TRAIL],
        GREEN,
    ));
    helper.assert_every_pixel_of_is(
        "refused-trail-seen",
        RED_RGBA,
        "the trail never written reads its red fallback",
    );

    let refused = helper.tick(&a_trail_delta(&kept, 2, SIDE / 2, &[READ_THE_CAMERA], BLUE));
    assert_eq!(
        refusal_of(&refused),
        Some(FrameProgramTickRefusal::ImportedSlotNamesNoFrame),
        "the tick at the new extent reads the camera it names no frame for"
    );

    helper.tick_ran(&a_trail_delta(
        &kept,
        3,
        SIDE,
        &[COPY_THE_PREVIOUS_TRAIL],
        BLUE,
    ));
    helper.assert_every_pixel_of_is(
        "refused-trail-seen",
        GREEN_RGBA,
        "the trail reads the green the last accepted tick wrote",
    );
}

/// A tick at a new extent dropped because every slot of the pool it exports
/// through is held, after the trail was resolved at that extent, leaves the
/// trail as the last tick that ran wrote it.
///
/// Red with what the tick replaced let go of as it resolves: the dropped
/// tick reallocates the trail at its extent and lets the green go, and the
/// next tick reallocates it again, never written, reading red.
#[test]
fn a_tick_dropped_for_every_output_slot_held_keeps_the_accepted_histories() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper =
        HelperDeclaringPrograms::of_the_node_over("held_trail", GpuContextLimitedAccess::new(gpu));
    let _seen = a_registered_texture(&helper.sandbox, "held-trail-seen", SIDE);
    let kept = a_trail_program(
        &helper,
        "held trail",
        "held-trail-seen",
        vec![EscalateRequestFrameProgramResource::Export(
            EscalateRequestExportedTexture {
                output_pool_key: "held-trail-out".to_string(),
                rotation_depth: 1,
                shape: EscalateRequestTextureShapeDeclared {
                    extent_rule: a_fixed_square(SIDE),
                    format: "rgba8_unorm".to_string(),
                    usage: vec![
                        "render_attachment".to_string(),
                        "texture_binding".to_string(),
                    ],
                },
            },
        )],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            3,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        ))],
    );

    let host = helper.sandbox.host_inner();
    let mut claims = Vec::new();
    let mut tick = 0;
    loop {
        tick += 1;
        assert!(
            tick <= 64,
            "the pool never ran out of slots its readers hold"
        );
        let enabled: &[u32] = if tick == 1 {
            &[COPY_THE_PREVIOUS_TRAIL]
        } else {
            &[]
        };
        let answered = helper.tick(&a_trail_delta(&kept, tick, SIDE, enabled, GREEN));
        match answered.outcome() {
            Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed) => {
                let exported = answered
                    .exported_frames()
                    .first()
                    .copied()
                    .expect("the tick names the frame it exported");
                let frame_id = host
                    .published_frame_id_of_the_gpu_pool_slot_frame(&exported.gpu_pool_slot_frame())
                    .expect("a frame of a pool this process holds");
                claims.push(
                    helper
                        .sandbox
                        .claim_surface_against_producer_reuse(&frame_id)
                        .expect("a frame just published is claimed"),
                );
            }
            Some(FrameProgramTickOutcome::EveryOutputSlotHeld) => break,
            other => panic!("tick {tick} was neither run nor dropped: {other:?}"),
        }
    }
    helper.assert_every_pixel_of_is(
        "held-trail-seen",
        RED_RGBA,
        "the trail never written reads its red fallback",
    );

    let dropped = helper.tick(&a_trail_delta(&kept, tick + 1, SIDE / 2, &[], BLUE));
    assert_eq!(
        dropped.outcome(),
        Some(FrameProgramTickOutcome::EveryOutputSlotHeld),
        "the tick at the new extent finds every slot held"
    );

    drop(claims);
    let _ = host.device().inner.wait_idle();
    read_until_no_list_runs(&helper);
    helper.tick_ran(&a_trail_delta(
        &kept,
        tick + 2,
        SIDE,
        &[COPY_THE_PREVIOUS_TRAIL],
        BLUE,
    ));
    helper.assert_every_pixel_of_is(
        "held-trail-seen",
        GREEN_RGBA,
        "the trail reads the green the last tick that ran wrote",
    );
}

/// The copy of the trail's previous view into the resource at 3, a texture
/// of half the side, run by [`COPY_THE_PREVIOUS_TRAIL_AT_HALF_THE_SIDE`].
fn copying_the_previous_trail_at_half_the_side() -> EscalateRequestPass {
    EscalateRequestPass::Copy(EscalateRequestCopyPass {
        name: Some("copy the previous trail at half the side".to_string()),
        source: 0,
        destination: 3,
        enable_bit: Some(COPY_THE_PREVIOUS_TRAIL_AT_HALF_THE_SIDE),
    })
}

/// A tick at a new extent that fails once its submission is queued, as one
/// whose hand-off or wait fails does, keeps the extent and the histories
/// it moved to: the next tick at that extent reads what it wrote.
///
/// Red with the tick settled by its answer rather than at its submit: the
/// failed tick puts back the trail of the extent before, and the next tick
/// reallocates it, never written, reading red.
#[test]
fn a_tick_failing_once_submitted_keeps_the_extent_and_histories_it_moved_to() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "submitted_trail",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "submitted-trail-seen", SIDE);
    let _seen_at_half = a_registered_texture(&helper.sandbox, "submitted-trail-half", SIDE / 2);
    let kept = a_trail_program(
        &helper,
        "submitted trail",
        "submitted-trail-seen",
        vec![a_surface("submitted-trail-half")],
        vec![copying_the_previous_trail_at_half_the_side()],
    );
    helper.tick_ran(&a_trail_delta(&kept, 1, SIDE, &[], GREEN));

    helper.registry.fail_the_next_tick_once_submitted();
    let failed = helper.tick(&a_trail_delta(&kept, 2, SIDE / 2, &[], BLUE));
    assert_eq!(
        refusal_of(&failed),
        Some(FrameProgramTickRefusal::RunRefused),
        "the tick fails once submitted"
    );

    helper.tick_ran(&a_trail_delta(
        &kept,
        3,
        SIDE / 2,
        &[COPY_THE_PREVIOUS_TRAIL_AT_HALF_THE_SIDE],
        RED,
    ));
    helper.assert_every_pixel_of_is(
        "submitted-trail-half",
        BLUE_RGBA,
        "the trail reads the blue the submitted tick wrote",
    );
}

/// A one-shot list refused, after resolving its own transient at another
/// shape, while a retained tick at a new extent is between resolving its
/// resources and declaring its passes, puts back only its own transient:
/// the retained tick runs into the trail it resolved, and the next tick
/// reads what it wrote.
///
/// Red with a refused tick putting back what every tick in flight replaced:
/// the one-shot puts back the trail of the extent before and lets go of the
/// one the retained tick is drawing into, and the next tick reallocates it,
/// never written, reading red.
#[test]
fn a_one_shot_refused_during_a_retained_tick_settles_only_what_it_replaced() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "interleaved_trail",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "interleaved-trail-seen", SIDE);
    let _seen_at_half = a_registered_texture(&helper.sandbox, "interleaved-trail-half", SIDE / 2);
    let kept = a_trail_program(
        &helper,
        "interleaved trail",
        "interleaved-trail-seen",
        vec![a_surface("interleaved-trail-half")],
        vec![copying_the_previous_trail_at_half_the_side()],
    );
    let a_one_shot_scratch_of = |side: u32, copied_into: &str| {
        let mut one_shot = a_program(
            "unused",
            vec![
                EscalateRequestFrameProgramResource::Transient(
                    EscalateRequestTextureHeldByTheEngine {
                        name: "scratch".to_string(),
                        shape: a_drawn_sampled_and_copied_shape(a_fixed_square(side)),
                    },
                ),
                a_surface(copied_into),
            ],
            vec![
                a_draw_pass(a_draw(
                    &helper.paint,
                    0,
                    None,
                    Some(RED),
                    a_fixed_square(side),
                )),
                EscalateRequestPass::Copy(EscalateRequestCopyPass {
                    name: Some("copy the scratch".to_string()),
                    source: 0,
                    destination: 1,
                    enable_bit: None,
                }),
            ],
            Vec::new(),
        );
        one_shot.program = None;
        EscalateRequest::DeclareFrameProgram(one_shot)
    };
    let response = answered(
        &helper.sandbox,
        &helper.registry,
        a_one_shot_scratch_of(SIDE, "interleaved-trail-seen"),
    );
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the one-shot holds its scratch: {response:?}"
    );
    helper.tick_ran(&a_trail_delta(&kept, 1, SIDE, &[], GREEN));

    let one_shot_answered = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (sandbox, registry, answered_into) = (
        helper.sandbox.clone(),
        std::sync::Arc::clone(&helper.registry),
        std::rc::Rc::clone(&one_shot_answered),
    );
    let refused_one_shot = a_one_shot_scratch_of(SIDE / 2, "a-surface-no-one-registered");
    tick_test_hooks::between_the_next_resolution_and_its_passes(move || {
        *answered_into.borrow_mut() = Some(answered(&sandbox, &registry, refused_one_shot));
    });
    helper.tick_ran(&a_trail_delta(&kept, 2, SIDE / 2, &[], BLUE));
    assert!(
        matches!(
            one_shot_answered.borrow().as_ref(),
            Some(EscalateResponse::Err(_))
        ),
        "the one-shot ran between the retained tick's resolution and its passes, and was refused"
    );

    helper.tick_ran(&a_trail_delta(
        &kept,
        3,
        SIDE / 2,
        &[COPY_THE_PREVIOUS_TRAIL_AT_HALF_THE_SIDE],
        RED,
    ));
    helper.assert_every_pixel_of_is(
        "interleaved-trail-half",
        BLUE_RGBA,
        "the trail reads the blue the retained tick wrote",
    );
}
