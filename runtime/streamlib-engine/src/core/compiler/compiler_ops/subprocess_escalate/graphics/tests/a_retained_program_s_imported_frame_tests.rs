// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained program's imported slot reads the frame each delta names by
//! its pool, slot and generation, checked against the generation the slot's
//! claim-table row publishes: a frame its slot has published past or is
//! retiring is refused as retired, one past what it publishes as not
//! published, and one of a format or usage other than the slot declares as
//! such. A frame read is claimed against its producer's reuse while its
//! reader names it, and until the last tick reading it completes.

use std::sync::Arc;

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::a_retained_program_across_frames_tests::{
    a_blue_painting, register_the_blue_paint, release,
};
use super::a_retained_program_s_batches_tests::{GpuHeldBack, read_until_no_list_runs};
use super::retained_frame_program_under_test::{
    BLUE, CYAN_RGBA, GREEN, HelperDeclaringPrograms, MAGENTA_RGBA, RED, a_camera_frame_painted,
    a_delta_of, a_draw, a_draw_pass, a_fixed_square, a_program, a_registered_texture, a_surface,
    an_imported_texture, an_imported_texture_created_for, generation_of, importing, paint_once,
    refusal_of,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExportedTexture, EscalateRequestFrameProgramResource,
    EscalateRequestTextureShapeDeclared,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseGpuPoolSlotFrame,
};
use crate::core::context::{ClaimsOfOneFrame, SurfaceClaimedAgainstProducerReuse};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{
    FrameProgramDelta, FrameProgramTickOutcome, FrameProgramTickRefusal,
    GpuPoolSlotFrameDescriptorBody,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// A program sampling an imported rgba8 texture `format` into the
/// registered texture `seen`.
fn a_reader_of_a_camera_frame_in(
    helper: &HelperDeclaringPrograms,
    name: &str,
    format: &str,
    seen: &str,
) -> EscalateResponseFrameProgramRetained {
    a_reader_of_a_camera_frame_created_for(helper, name, format, &["texture_binding"], seen)
}

/// A program sampling an imported texture `format` created for at least
/// `usage` into the registered texture `seen`.
fn a_reader_of_a_camera_frame_created_for(
    helper: &HelperDeclaringPrograms,
    name: &str,
    format: &str,
    usage: &[&str],
    seen: &str,
) -> EscalateResponseFrameProgramRetained {
    helper.declare_ok(a_program(
        name,
        vec![
            an_imported_texture_created_for(format, usage),
            a_surface(seen),
        ],
        vec![a_draw_pass(a_draw(
            &helper.invert,
            1,
            Some(0),
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ))
}

/// An imported frame is re-checked each tick against the generation its
/// slot's claim-table row publishes: the frame published reads, one its
/// slot has since published past is refused as retired, and one past what
/// it publishes as not published, each naming the import; a frame of a
/// format other than its slot declares is refused as such.
///
/// Red with the generation check reverted: the retired frame's id resolves
/// to the slot's texture, and the tick reads the newer frame's green as the
/// retired one's.
#[test]
fn an_import_s_generation_is_rechecked_and_a_retired_frame_is_refused() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "camera_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "imported-seen", SIDE);
    let first = a_camera_frame_painted(&helper, RED);
    let kept =
        a_reader_of_a_camera_frame_in(&helper, "camera reader", "rgba8_unorm", "imported-seen");
    let with_the_frame = |tick: u64, frame: &EscalateResponseGpuPoolSlotFrame, generation: u64| {
        let mut delta: Box<FrameProgramDelta> = a_delta_of(&kept, tick);
        delta.imported[0] = importing(frame, generation);
        delta
    };
    assert_eq!(kept.imports, vec![0]);
    helper.tick_ran(&with_the_frame(1, &first, generation_of(&first)));
    helper.assert_every_pixel_of_is("imported-seen", CYAN_RGBA, "the camera's red, inverted");
    // The reader leases the first frame while it names it; once it names
    // another and its ticks complete, the camera may hand the slot out again.
    let moved_on_to = a_camera_frame_painted(&helper, BLUE);
    helper.tick_ran(&with_the_frame(
        2,
        &moved_on_to,
        generation_of(&moved_on_to),
    ));
    read_until_no_list_runs(&helper);

    let republished = (0..16)
        .map(|_| a_camera_frame_painted(&helper, GREEN))
        .find(|frame| frame.pool == first.pool && frame.slot == first.slot)
        .expect("the camera's pool hands its first slot out again");
    assert!(generation_of(&republished) > generation_of(&first));

    let retired = helper.tick(&with_the_frame(3, &first, generation_of(&first)));
    assert_eq!(retired.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        (refusal_of(&retired), retired.refused_subject),
        (Some(FrameProgramTickRefusal::ImportedFrameRetired), 0)
    );
    let not_yet = helper.tick(&with_the_frame(4, &first, generation_of(&republished) + 1));
    assert_eq!(
        (refusal_of(&not_yet), not_yet.refused_subject),
        (Some(FrameProgramTickRefusal::ImportedFrameNotPublished), 0)
    );
    helper.tick_ran(&with_the_frame(
        5,
        &republished,
        generation_of(&republished),
    ));
    helper.assert_every_pixel_of_is(
        "imported-seen",
        MAGENTA_RGBA,
        "the camera's republished green, inverted",
    );

    let of_another_format =
        a_reader_of_a_camera_frame_in(&helper, "half floats", "rgba16_float", "imported-seen");
    let mut delta = a_delta_of(&of_another_format, 6);
    delta.imported[0] = importing(&republished, generation_of(&republished));
    let refused = helper.tick(&delta);
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (
            Some(FrameProgramTickRefusal::ImportedFrameOfAnotherShape),
            0
        )
    );
}

/// A frame whose slot's claim-table row is retiring it, its generation still
/// the one the row publishes, is refused as retired, as one the row has
/// published past is.
///
/// Red with the retiring bit unread: the retiring frame passes the
/// generation check, and the claim taken after it does not see the bit, so
/// the frame is read.
#[test]
fn a_frame_its_row_is_retiring_is_refused_as_retired() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "retiring_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "retiring-seen", SIDE);
    let frame = a_camera_frame_painted(&helper, RED);
    let kept =
        a_reader_of_a_camera_frame_in(&helper, "retiring reader", "rgba8_unorm", "retiring-seen");
    let mut delta = a_delta_of(&kept, 1);
    delta.imported[0] = importing(&frame, generation_of(&frame));
    helper.tick_ran(&delta);
    assert!(
        helper
            .sandbox
            .host_inner()
            .retire_the_frame_a_gpu_pool_slot_row_publishes(&body_of(&frame)),
        "no claim holds the camera's frame once its reader's tick completed"
    );
    let mut delta = a_delta_of(&kept, 2);
    delta.imported[0] = importing(&frame, generation_of(&frame));
    let retiring = helper.tick(&delta);
    assert_eq!(
        (refusal_of(&retiring), retiring.refused_subject),
        (Some(FrameProgramTickRefusal::ImportedFrameRetired), 0),
        "a frame its row is retiring is refused as retired"
    );
}

/// A frame another process claims while its pool tests the slot for reuse, its row marked
/// retiring until the pool looks for a claim the second time and takes the mark back, is read.
///
/// Red with the mark alone refusing a frame: the claimed frame is refused as retired, one frame
/// dropped.
#[test]
fn a_claimed_frame_is_read_while_its_row_is_marked_retiring() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "claimed_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "claimed-seen", SIDE);
    let frame = a_camera_frame_painted(&helper, GREEN);
    let kept =
        a_reader_of_a_camera_frame_in(&helper, "claimed reader", "rgba8_unorm", "claimed-seen");
    assert!(
        helper
            .sandbox
            .host_inner()
            .claim_the_frame_a_gpu_pool_slot_row_is_marked_retiring(
                &body_of(&frame),
                streamlib_ipc_types::GpuPoolClaimantColumn::at(9).expect("a column of the row"),
            ),
        "a frame just published is claimed"
    );
    let mut delta = a_delta_of(&kept, 1);
    delta.imported[0] = importing(&frame, generation_of(&frame));
    helper.tick_ran(&delta);
    helper.assert_every_pixel_of_is("claimed-seen", MAGENTA_RGBA, "the camera's green, inverted");
}

/// A frame created for less than the usage its slot declares is refused as
/// of another shape: a bgra8 frame drawn into and exported for sampling, a
/// format no device widens to a storage image as it exports it, read by a
/// slot declaring it stored to.
///
/// Red with the usage unchecked: the frame is read by a slot declaring a
/// usage it was not created for.
#[test]
fn a_frame_created_for_less_than_its_slot_s_usage_is_refused() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "asking_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "asking-seen", SIDE);
    let frame = a_bgra8_frame_exported(
        &helper,
        "narrow-camera",
        &["render_attachment", "texture_binding"],
    );
    assert!(
        !texture_of_the_frame_was_created_for(&helper, &frame, TextureUsages::STORAGE_BINDING),
        "the bgra8 frame is exported for sampling, not to be stored to"
    );
    let asking_for_more = a_reader_of_a_camera_frame_created_for(
        &helper,
        "asking for more",
        "bgra8_unorm",
        &["texture_binding", "storage_binding"],
        "asking-seen",
    );
    let mut delta = a_delta_of(&asking_for_more, 1);
    delta.imported[0] = importing(&frame, generation_of(&frame));
    let refused = helper.tick(&delta);
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (
            Some(FrameProgramTickRefusal::ImportedFrameOfAnotherShape),
            0
        ),
        "a frame not created to be stored to is refused by a slot storing to it"
    );
}

/// A slot that only samples reads a frame its node did not create to be
/// sampled, through a copy, and the next one, which it did, as it is: a node
/// that names no `texture_binding` for its picture is read all the same.
///
/// Red with a slot of a texture taking only a frame created for its usage: the
/// first tick is refused, its frame of another shape. Red with the copy at the
/// head of the tick left out: the first tick samples a texture nothing wrote.
#[test]
fn a_frame_not_created_to_be_sampled_is_sampled_through_a_copy() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "copying_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "copied-seen", SIDE);
    let only_drawn_into =
        a_bgra8_frame_exported(&helper, "drawn-into-camera", &["render_attachment"]);
    assert!(
        !texture_of_the_frame_was_created_for(
            &helper,
            &only_drawn_into,
            TextureUsages::TEXTURE_BINDING
        ),
        "the bgra8 frame is exported to be drawn into, not sampled"
    );
    let sampled = a_bgra8_frame_exported(
        &helper,
        "narrow-camera",
        &["render_attachment", "texture_binding"],
    );
    let reader =
        a_reader_of_a_camera_frame_in(&helper, "copying reader", "bgra8_unorm", "copied-seen");
    for (tick, frame, why) in [
        (1, &only_drawn_into, "the frame only drawn into, inverted"),
        (2, &sampled, "the frame created to be sampled, inverted"),
    ] {
        paint_seen_over(&helper, "copied-seen");
        let mut delta = a_delta_of(&reader, tick);
        delta.imported[0] = importing(frame, generation_of(frame));
        helper.tick_ran(&delta);
        helper.assert_every_pixel_of_is(
            "copied-seen",
            [255 - RED_OF_AN_EXPORTED_BGRA8_FRAME, 255, 255, 255],
            why,
        );
    }
}

/// Draw blue over the registered texture `seen`, so what a tick drew into it
/// before is not taken for what the next one draws.
fn paint_seen_over(helper: &HelperDeclaringPrograms, seen: &str) {
    paint_once(helper, a_surface(seen), BLUE, SIDE);
}

/// The unorm8 red of every pixel of an [`a_bgra8_frame_exported`].
const RED_OF_AN_EXPORTED_BGRA8_FRAME: u8 = 200;

/// The frame of the node output pool `output_pool_key`, `SIDE`² bgra8 created
/// for `usage`, which a one-shot drew.
fn a_bgra8_frame_exported(
    helper: &HelperDeclaringPrograms,
    output_pool_key: &str,
    usage: &[&str],
) -> EscalateResponseGpuPoolSlotFrame {
    let mut registration = register_from_slang(
        "narrow-bgra8-paint",
        &frame_number_fragment_slang(RED_OF_AN_EXPORTED_BGRA8_FRAME),
    );
    registration.pipeline_state.attachment_color_formats = vec!["bgra8_unorm".to_string()];
    let kernel_id =
        register_graphics_kernel_or_panic(&helper.sandbox, &helper.registry, registration)
            .handle_id;
    let mut one_shot = a_program(
        "unused",
        vec![EscalateRequestFrameProgramResource::Export(
            EscalateRequestExportedTexture {
                output_pool_key: output_pool_key.to_string(),
                rotation_depth: 1,
                shape: EscalateRequestTextureShapeDeclared {
                    extent_rule: a_fixed_square(SIDE),
                    format: "bgra8_unorm".to_string(),
                    usage: usage.iter().map(|usage| usage.to_string()).collect(),
                },
            },
        )],
        vec![a_draw_pass(a_draw(
            &kernel_id,
            0,
            None,
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    );
    one_shot.program = None;
    let response = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(one_shot),
    );
    let EscalateResponse::Ok(ok) = response else {
        panic!("exporting the bgra8 frame was refused: {response:?}");
    };
    ok.exported_frames
        .and_then(|mut frames| frames.pop())
        .and_then(|frame| frame.gpu_pool_slot_frame)
        .expect("a frame of a pool whose slots lease claim-table rows names its row")
}

/// Whether the texture of `frame` was created for at least `usage`.
fn texture_of_the_frame_was_created_for(
    helper: &HelperDeclaringPrograms,
    frame: &EscalateResponseGpuPoolSlotFrame,
    usage: TextureUsages,
) -> bool {
    let host = helper.sandbox.host_inner();
    let surface_id = host
        .published_frame_id_of_the_gpu_pool_slot_frame(&body_of(frame))
        .expect("a frame of a pool this process holds");
    host.resolve_texture_registration_by_surface_id(&surface_id, None, 0, 0)
        .expect("the frame's texture is registered")
        .texture()
        .was_created_for(usage)
}

/// The descriptor body of `frame`.
fn body_of(frame: &EscalateResponseGpuPoolSlotFrame) -> GpuPoolSlotFrameDescriptorBody {
    importing(frame, generation_of(frame)).into()
}

/// A frame a tick imports is claimed against its producer's reuse before
/// the tick resolves it, and the claim is held with what the tick's
/// submission reads: while the GPU is held back from the tick the claim
/// lives, it stays while its reader still names the frame, and once the
/// reader names another frame and the tick reading it completes, it is let
/// go of.
///
/// Red with the claim not taken: no claim is held while the tick's
/// submission reads the frame, so its producer may hand the slot out again
/// between the check of its generation and the read.
#[test]
fn an_imported_frame_is_claimed_until_the_tick_reading_it_completes() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "claimed_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = picture_whose_writes_signal(&helper.sandbox, "claimed-seen");
    let first = a_camera_frame_painted(&helper, RED);
    let kept =
        a_reader_of_a_camera_frame_in(&helper, "claimed reader", "rgba8_unorm", "claimed-seen");
    let claims_before = SurfaceClaimedAgainstProducerReuse::held_in_this_process();

    let held_back = GpuHeldBack::holding_the_next_list_of(&helper);
    let gpu_held = held_back.guard();
    let mut delta = a_delta_of(&kept, 1);
    delta.imported[0] = importing(&first, generation_of(&first));
    let reading = helper.tick_ran(&delta);
    assert_eq!(
        reading.outcome(),
        Some(FrameProgramTickOutcome::Submitted),
        "a tick that draws is answered at its submit"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::held_in_this_process(),
        claims_before + 1,
        "the imported frame is claimed while the tick's submission is held back"
    );

    gpu_held.let_go();
    read_until_no_list_runs(&helper);
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::held_in_this_process(),
        claims_before + 1,
        "the frame stays leased while its reader names it"
    );

    let next = a_camera_frame_painted(&helper, GREEN);
    let mut delta = a_delta_of(&kept, 2);
    delta.imported[0] = importing(&next, generation_of(&next));
    helper.tick_ran(&delta);
    read_until_no_list_runs(&helper);
    let surface_id_of = |frame: &EscalateResponseGpuPoolSlotFrame| {
        helper
            .sandbox
            .host_inner()
            .published_frame_id_of_the_gpu_pool_slot_frame(&body_of(frame))
            .expect("a frame of a pool this process holds")
    };
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&surface_id_of(&first)),
        ClaimsOfOneFrame { taken: 1, held: 0 },
        "the first frame's claim is let go once its reader names the next and the tick \
         reading that completes"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::claims_of_the_frame(&surface_id_of(&next)),
        ClaimsOfOneFrame { taken: 1, held: 1 },
        "the frame the reader names now is held"
    );
}

/// A program running a compute kernel lets go of the frame it last read as
/// its helper releases the kernel, never ticked again: while the GPU still
/// reads the frame the claim lives, the release waiting for none of it, and
/// once the tick reading it completes the producer has its slot again.
///
/// Red with the release leaving the program alone: the frame stays claimed
/// until the helper ends.
#[test]
fn a_program_whose_kernel_is_released_lets_go_of_the_frame_it_last_read() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "reader_whose_kernel_is_released",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = picture_whose_writes_signal(&helper.sandbox, "released-reader-seen");
    let kernel_id = register_the_blue_paint(&helper);
    let (mut request, painted) = a_blue_painting(
        &helper,
        "released reader",
        &kernel_id,
        "released-reader-paint",
    );
    helper
        .sandbox
        .escalate(|full| {
            let completion_timeline =
                HostVulkanTimelineSemaphore::new(full.host_vulkan_device_arc()?.device(), 0)?;
            full.register_texture_with_completion_timeline(
                "released-reader-paint",
                painted.texture().clone(),
                Some(Arc::new(completion_timeline)),
            );
            Ok(())
        })
        .expect("a storage image whose writes signal");
    request.resources.push(an_imported_texture("rgba8_unorm"));
    request.resources.push(a_surface("released-reader-seen"));
    request.passes.push(a_draw_pass(a_draw(
        &helper.invert,
        2,
        Some(1),
        None,
        a_fixed_square(SIDE),
    )));
    let frame = a_camera_frame_painted(&helper, RED);
    let kept = helper.declare_ok(request);
    let claims_before = SurfaceClaimedAgainstProducerReuse::held_in_this_process();

    let held_back = GpuHeldBack::holding_the_next_list_of(&helper);
    let gpu_held = held_back.guard();
    let mut delta = a_delta_of(&kept, 1);
    delta.imported[0] = importing(&frame, generation_of(&frame));
    assert_eq!(
        helper.tick_ran(&delta).outcome(),
        Some(FrameProgramTickOutcome::Submitted),
        "the tick is answered while the GPU is held back"
    );
    release(&helper, &kernel_id);
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::held_in_this_process(),
        claims_before + 1,
        "the frame stays claimed while the GPU reads it"
    );

    gpu_held.let_go();
    read_until_no_list_runs(&helper);
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::held_in_this_process(),
        claims_before,
        "a program that runs no more keeps no frame from its producer"
    );
}

/// A program reading two imported frames, of `seen`'s draw from the first
/// and a second checked to be rgba16, both sampled into `seen`.
fn a_reader_of_two_frames(
    helper: &HelperDeclaringPrograms,
    seen: &str,
) -> EscalateResponseFrameProgramRetained {
    helper.declare_ok(a_program(
        "two imports",
        vec![
            an_imported_texture("rgba8_unorm"),
            an_imported_texture("rgba16_float"),
            a_surface(seen),
        ],
        vec![a_draw_pass(a_draw(
            &helper.invert,
            2,
            Some(0),
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ))
}

/// A tick refused after it claimed a frame, here for its second import, of
/// another shape than its slot, lets the claim on the first go with it: the
/// claims this process holds return to what they were.
///
/// Red with the claims a refused tick took kept past it: the first frame's
/// claim outlives the refusal.
#[test]
fn a_tick_refused_after_a_claim_lets_the_claim_go() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "refused_after_a_claim",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "refused-after-a-claim-seen", SIDE);
    let frame = a_camera_frame_painted(&helper, RED);
    let kept = a_reader_of_two_frames(&helper, "refused-after-a-claim-seen");
    let claims_before = SurfaceClaimedAgainstProducerReuse::held_in_this_process();
    let mut delta = a_delta_of(&kept, 1);
    delta.imported[0] = importing(&frame, generation_of(&frame));
    delta.imported[1] = importing(&frame, generation_of(&frame));
    let refused = helper.tick(&delta);
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (
            Some(FrameProgramTickRefusal::ImportedFrameOfAnotherShape),
            1
        ),
        "the second import, an rgba8 frame in an rgba16 slot, is refused"
    );
    assert_eq!(
        SurfaceClaimedAgainstProducerReuse::held_in_this_process(),
        claims_before,
        "the claim the refused tick took on its first import is let go"
    );
}

/// A frame its producer was answered with is retired as its write is found
/// never to come, a reader of an earlier tick still holding it: that reader
/// and every later one are refused, and the producer paints on.
///
/// Fail-without-fix: retire it only where nobody holds the slot, and the one
/// reader that picked it up lets every other read it.
#[test]
fn a_frame_whose_pixels_never_come_is_refused_to_every_reader_after() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "camera_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let host = helper.sandbox.host_inner();
    let _seen = ["seen-by-a-holder", "seen-by-another"]
        .map(|seen| a_registered_texture(&helper.sandbox, seen, SIDE));
    let frame = a_camera_frame_painted(&helper, RED);
    let holder =
        a_reader_of_a_camera_frame_in(&helper, "holder", "rgba8_unorm", "seen-by-a-holder");
    let another =
        a_reader_of_a_camera_frame_in(&helper, "another", "rgba8_unorm", "seen-by-another");
    let with_the_frame = |kept: &EscalateResponseFrameProgramRetained,
                          tick: u64,
                          frame: &EscalateResponseGpuPoolSlotFrame| {
        let mut delta: Box<FrameProgramDelta> = a_delta_of(kept, tick);
        delta.imported[0] = importing(frame, generation_of(frame));
        delta
    };
    helper.tick_ran(&with_the_frame(&holder, 1, &frame));
    let named = importing(&frame, generation_of(&frame));
    let published_frame_id = host
        .published_frame_id_of_the_gpu_pool_slot_frame(&GpuPoolSlotFrameDescriptorBody {
            pool: named.pool,
            slot: named.slot,
            generation: named.generation,
            timeline_value: 0,
            image_layout: 0,
        })
        .expect("a frame of a pool this process holds");

    let retire = helper
        .registry
        .what_retires_frames_whose_pixels_never_come(host, vec![published_frame_id]);
    retire();

    for (kept, tick) in [(&another, 1), (&holder, 2)] {
        assert_eq!(
            refusal_of(&helper.tick(&with_the_frame(kept, tick, &frame))),
            Some(FrameProgramTickRefusal::ImportedFrameRetired)
        );
    }
    let next = a_camera_frame_painted(&helper, GREEN);
    helper.tick_ran(&with_the_frame(&another, 2, &next));
    helper.assert_every_pixel_of_is(
        "seen-by-another",
        MAGENTA_RGBA,
        "the camera's next frame, inverted",
    );
}
