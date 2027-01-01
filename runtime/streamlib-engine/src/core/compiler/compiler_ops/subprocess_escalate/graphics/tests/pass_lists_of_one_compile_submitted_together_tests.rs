// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pass lists of one compile, each recorded on its own outside the lock
//! every pass list submits under, then submitted together: one queue
//! submission for them all, a list that found an image in a layout a list
//! ahead of it moves recorded again first, and a list that found a slot it
//! needs reserved by another list submitted once the rest are.

use std::sync::Arc;

use super::concurrent_helper_draw_batch_tests::{
    SIDE, red_of_every_pixel, shade_of, the_shaded_kernel,
};
use super::*;
use crate::core::Result;
use crate::core::context::TextureAccessLeft;
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, DeclaredKernel, KernelInterface, LoadOp, PassDeclaration, PassKind,
    RasterDraw, RasterPass, ResourceAccess, UniformBufferFill,
};
use crate::core::context::{
    BoundKernel, BoundResource, GpuContextFullAccess, OneOffAcquisitionCountedForItsNode,
    PassListBoundForOneSubmission, PassListSubmittedWithOthers, PooledTextureHandle,
};
use crate::core::performance_recording::tests::{
    recordings_saved_in, slices_of_the_file_at, the_show,
};
use crate::core::rhi::{DrawCall, GpuQueueSubmissionsSnapshot, ScissorRect};
use crate::core::runtime::LoadedProjectTag;
use crate::vulkan::rhi::naming_whose_work_this_thread_submits;

/// A texture created for `usage`, registered as `surface_id`, never written.
pub(super) fn a_texture_never_written(
    full: &GpuContextFullAccess,
    surface_id: &str,
    usage: TextureUsages,
) -> Result<OneOffAcquisitionCountedForItsNode<PooledTextureHandle>> {
    let texture = full.acquire_texture(
        &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(usage),
    )?;
    full.register_texture_left_as(
        surface_id,
        texture.texture().clone(),
        TextureAccessLeft::never_written(),
    );
    Ok(texture)
}

/// A target the tests draw into, registered as `surface_id`, never written.
pub(super) fn a_target(
    full: &GpuContextFullAccess,
    surface_id: &str,
) -> Result<OneOffAcquisitionCountedForItsNode<PooledTextureHandle>> {
    a_texture_never_written(
        full,
        surface_id,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
    )
}

/// One draw of `helper`'s shaded kernel `kernel_id` in `red` into the
/// texture registered as `surface_id`, starting as `load` says, over
/// `scissor` where one is named: bound, ready to lower.
pub(super) fn a_draw_of_the_shade(
    full: &GpuContextFullAccess,
    helper: &EscalateHandleRegistry,
    kernel_id: &str,
    surface_id: &str,
    red: u8,
    load: LoadOp,
    scissor: Option<ScissorRect>,
) -> Result<PassListBoundForOneSubmission> {
    let host = full.host_inner();
    let kernel = helper
        .graphics_kernel_the_helper_draws(host, kernel_id)
        .expect("a helper draws the kernel it registered");
    let mut bound = PassListBoundForOneSubmission::default();
    let bound_kernel_id =
        bound.bind_the_kernel(kernel_id, BoundKernel::Graphics(Arc::clone(&kernel)));
    let registration = full.resolve_texture_registration_by_surface_id(surface_id, None, 0, 0)?;
    let picture = bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration));
    bound.push(PassDeclaration {
        name: format!("{surface_id} in {red}"),
        kind: PassKind::Raster(RasterPass {
            draws: None,
            kernel: DeclaredKernel {
                kernel_id: bound_kernel_id,
                interface: Arc::new(KernelInterface::of_graphics_kernel_bindings(
                    &kernel.bindings(),
                )),
            },
            draw: RasterDraw::Draw(DrawCall {
                vertex_count: 3,
                instance_count: 1,
                first_vertex: 0,
                first_instance: 0,
                viewport: None,
                scissor,
            }),
            index_ranges: None,
            meshes: None,
            extent: (SIDE, SIDE),
            push_constants: Vec::new(),
            uniform_buffers: vec![UniformBufferFill {
                binding: 0,
                bytes: shade_of(red),
            }],
        }),
        accesses: vec![ResourceAccess::target(
            picture,
            AccessUsage::ColorTarget { location: 0 },
            load,
        )],
    })?;
    Ok(bound)
}

/// Prepare each of `lists` in turn, each recorded before any is submitted,
/// then submit them together: what each became.
pub(super) fn prepare_each_then_submit_together(
    full: &GpuContextFullAccess,
    lists: &[&PassListBoundForOneSubmission],
) -> Result<Vec<PassListSubmittedWithOthers>> {
    let host = full.host_inner();
    let mut prepared = Vec::with_capacity(lists.len());
    for bound in lists {
        prepared.push(host.prepare_the_lowered_passes_to_submit_with_others(
            host.lower_the_pass_list(bound)?,
            None,
        ));
    }
    Ok(host.submit_the_pass_lists_prepared_together(prepared))
}

/// [`prepare_each_then_submit_together`], waiting for each list, none of them
/// refused: the submission each went to the queue in.
pub(super) fn submit_together_and_wait_for_each(
    full: &GpuContextFullAccess,
    lists: &[&PassListBoundForOneSubmission],
) -> Result<Vec<Option<GpuQueueSubmissionsSnapshot>>> {
    let mut submissions = Vec::with_capacity(lists.len());
    for list in prepare_each_then_submit_together(full, lists)? {
        let in_flight = list.in_flight?;
        submissions.push(in_flight.submission());
        full.host_inner().wait_for_the_pass_list(in_flight)?;
    }
    Ok(submissions)
}

/// Two helpers' lists of one compile, each drawing its own shade into its
/// own target, go to the queue in one submission: both are answered with
/// the one submission, and each target holds its own list's shade.
///
/// Red with each list handed to the queue in a submission of its own: the
/// two lists name different submissions.
#[test]
fn the_lists_of_one_compile_go_to_the_queue_in_one_submission() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("the lists of one compile in one submission: no GPU — skipping");
        return;
    };
    let helpers = [EscalateHandleRegistry::new(), EscalateHandleRegistry::new()];
    let kernel_id = the_shaded_kernel(&sandbox, &helpers[0]);
    assert_eq!(the_shaded_kernel(&sandbox, &helpers[1]), kernel_id);
    let draws = [("one-submission-first", 40), ("one-submission-second", 200)];

    let (submissions, targets) = sandbox
        .escalate(|full| {
            let mut targets = Vec::new();
            let mut lists = Vec::new();
            for (helper, (surface_id, red)) in helpers.iter().zip(draws) {
                targets.push(a_target(full, surface_id)?);
                lists.push(a_draw_of_the_shade(
                    full,
                    helper,
                    &kernel_id,
                    surface_id,
                    red,
                    LoadOp::Clear(ClearValue::Color([0.0; 4])),
                    None,
                )?);
            }
            let submissions =
                submit_together_and_wait_for_each(full, &lists.iter().collect::<Vec<_>>())?;
            Ok((submissions, targets))
        })
        .expect("the lists of one compile run");

    assert!(submissions[0].is_some(), "the first list submits");
    assert_eq!(
        submissions[0], submissions[1],
        "both lists go to the queue in one submission"
    );
    for ((surface_id, red), target) in draws.iter().zip(&targets) {
        assert!(
            red_of_every_pixel(&sandbox, target)
                .iter()
                .all(|drawn| drawn == red),
            "{surface_id} holds its own list's shade"
        );
        sandbox.host_inner().unregister_texture(surface_id);
    }
}

/// Two lists of one compile draw into one target, the second keeping what
/// the first drew and drawing over its left half only. Both are recorded
/// before either is submitted, finding the target never written; the first
/// then leaves it holding what it drew, so the second is recorded again at
/// the submit, finding it so: the left half holds the second's shade and
/// the right half the first's.
///
/// Red without the second list recorded again: it starts from a target
/// never written, cleared, and the right half holds no shade.
#[test]
fn a_list_that_found_an_image_where_a_list_ahead_of_it_moves_it_from_is_recorded_again() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a list recorded again at its submit: no GPU — skipping");
        return;
    };
    let helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let surface_id = "recorded-again-target";
    let recorded_again_before = sandbox.host_inner().pass_lists_recorded_again();

    let target = sandbox
        .escalate(|full| {
            let target = a_target(full, surface_id)?;
            let first = a_draw_of_the_shade(
                full,
                &helper,
                &kernel_id,
                surface_id,
                60,
                LoadOp::Clear(ClearValue::Color([0.0; 4])),
                None,
            )?;
            let over_the_left_half = a_draw_of_the_shade(
                full,
                &helper,
                &kernel_id,
                surface_id,
                220,
                LoadOp::Load,
                Some(ScissorRect {
                    x: 0,
                    y: 0,
                    width: SIDE / 2,
                    height: SIDE,
                }),
            )?;
            submit_together_and_wait_for_each(full, &[&first, &over_the_left_half])?;
            Ok(target)
        })
        .expect("both lists run");

    assert_eq!(
        sandbox.host_inner().pass_lists_recorded_again() - recorded_again_before,
        1,
        "the second list is recorded again at the submit"
    );
    let reds = red_of_every_pixel(&sandbox, &target);
    for (index, red) in reds.iter().enumerate() {
        let column = index as u32 % SIDE;
        let expected = if column < SIDE / 2 { 220 } else { 60 };
        assert_eq!(*red, expected, "the pixel at column {column}");
    }
    sandbox.host_inner().unregister_texture(surface_id);
}

/// Three lists of one compile drawing one helper's kernel, whose ring holds
/// two slots: the third finds both reserved by the lists ahead of it, waits
/// for neither, and is recorded and submitted once they are, on its own.
/// Each target holds its own list's shade.
///
/// Red with a list waiting for a slot another list of its compile reserved:
/// the third list's preparation waits on lists that submit only once it is
/// prepared, and is refused once its wait runs out.
#[test]
fn a_list_finding_a_slot_reserved_by_another_list_of_its_compile_submits_after_the_rest() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a list submitted after the rest of its compile: no GPU — skipping");
        return;
    };
    let helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let draws = [
        ("after-the-rest-first", 30),
        ("after-the-rest-second", 130),
        ("after-the-rest-third", 230),
    ];

    let (submissions, targets) = sandbox
        .escalate(|full| {
            let mut targets = Vec::new();
            let mut lists = Vec::new();
            for (surface_id, red) in draws {
                targets.push(a_target(full, surface_id)?);
                lists.push(a_draw_of_the_shade(
                    full,
                    &helper,
                    &kernel_id,
                    surface_id,
                    red,
                    LoadOp::Clear(ClearValue::Color([0.0; 4])),
                    None,
                )?);
            }
            let submissions =
                submit_together_and_wait_for_each(full, &lists.iter().collect::<Vec<_>>())?;
            Ok((submissions, targets))
        })
        .expect("every list of the compile runs");

    assert_eq!(
        submissions[0], submissions[1],
        "the first two submit together"
    );
    assert_ne!(
        submissions[2], submissions[0],
        "the third submits once the rest have"
    );
    for ((surface_id, red), target) in draws.iter().zip(&targets) {
        assert!(
            red_of_every_pixel(&sandbox, target)
                .iter()
                .all(|drawn| drawn == red),
            "{surface_id} holds its own list's shade"
        );
        sandbox.host_inner().unregister_texture(surface_id);
    }
}

/// A list prepared on a context of its own, which submits under a lock of
/// its own, is submitted once the rest of its compile are, on its own,
/// letting go of what it reserved: round after round, each target holds its
/// own list's shade and neither list finds a slot of its two-slot ring held.
///
/// Red with a list of another context submitted with the rest: what it
/// reserved is never let go of under its own lock, and by its third round
/// its ring is reserved through, so it waits for a slot no list lets go of.
#[test]
fn a_list_prepared_on_another_context_is_submitted_once_the_rest_are_round_after_round() {
    let (Some(sandbox), Some(other_sandbox)) = (
        make_gpu_sandbox_if_available(),
        make_gpu_sandbox_if_available(),
    ) else {
        println!("lists of two contexts in one compile: no GPU — skipping");
        return;
    };
    let helper = EscalateHandleRegistry::new();
    let other_helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let other_kernel_id = the_shaded_kernel(&other_sandbox, &other_helper);

    for (round, red) in [(1, 50), (2, 110), (3, 170), (4, 230)] {
        let surface_id = format!("two-contexts-{round}");
        let other_surface_id = format!("two-contexts-other-{round}");
        let (target, other_target) = sandbox
            .escalate(|full| {
                other_sandbox.escalate(|other_full| {
                    let target = a_target(full, &surface_id)?;
                    let other_target = a_target(other_full, &other_surface_id)?;
                    let list = a_draw_of_the_shade(
                        full,
                        &helper,
                        &kernel_id,
                        &surface_id,
                        red,
                        LoadOp::Clear(ClearValue::Color([0.0; 4])),
                        None,
                    )?;
                    let other_list = a_draw_of_the_shade(
                        other_full,
                        &other_helper,
                        &other_kernel_id,
                        &other_surface_id,
                        255 - red,
                        LoadOp::Clear(ClearValue::Color([0.0; 4])),
                        None,
                    )?;
                    let (host, other_host) = (full.host_inner(), other_full.host_inner());
                    let prepared = vec![
                        host.prepare_the_lowered_passes_to_submit_with_others(
                            host.lower_the_pass_list(&list)?,
                            None,
                        ),
                        other_host.prepare_the_lowered_passes_to_submit_with_others(
                            other_host.lower_the_pass_list(&other_list)?,
                            None,
                        ),
                    ];
                    let mut submitted = host.submit_the_pass_lists_prepared_together(prepared);
                    let other_in_flight = submitted.pop().expect("two lists answered").in_flight?;
                    let in_flight = submitted.pop().expect("two lists answered").in_flight?;
                    host.wait_for_the_pass_list(in_flight)?;
                    other_host.wait_for_the_pass_list(other_in_flight)?;
                    Ok((target, other_target))
                })
            })
            .unwrap_or_else(|refusal| panic!("round {round}: {refusal}"));

        assert!(
            red_of_every_pixel(&sandbox, &target)
                .iter()
                .all(|drawn| *drawn == red),
            "round {round}: the first context's list draws its shade"
        );
        assert!(
            red_of_every_pixel(&other_sandbox, &other_target)
                .iter()
                .all(|drawn| *drawn == 255 - red),
            "round {round}: the other context's list draws its shade"
        );
        sandbox.host_inner().unregister_texture(&surface_id);
        other_sandbox
            .host_inner()
            .unregister_texture(&other_surface_id);
    }
}

/// Two lists of one compile, each drawing `helper`'s shade into a target of
/// its own named in `draws`, bound and ready to lower, with their targets.
fn two_draws_into_targets_of_their_own(
    full: &GpuContextFullAccess,
    helper: &EscalateHandleRegistry,
    kernel_id: &str,
    draws: [(&str, u8); 2],
) -> Result<(
    Vec<PassListBoundForOneSubmission>,
    Vec<OneOffAcquisitionCountedForItsNode<PooledTextureHandle>>,
)> {
    let mut lists = Vec::new();
    let mut targets = Vec::new();
    for (surface_id, red) in draws {
        targets.push(a_target(full, surface_id)?);
        lists.push(a_draw_of_the_shade(
            full,
            helper,
            kernel_id,
            surface_id,
            red,
            LoadOp::Clear(ClearValue::Color([0.0; 4])),
            None,
        )?);
    }
    Ok((lists, targets))
}

/// Two lists of one compile, each prepared and then dropped before the
/// compile submits it, as a list is when its submission panics, let go of
/// the two slots of the ring they reserved: two lists of the next compile
/// find both free and go to the queue together.
///
/// Red with a list dropped holding its reservations: both slots stay
/// reserved, so each list of the next compile is left until the rest are
/// submitted and then waits, on its own, for a slot no list lets go of.
#[test]
fn a_list_dropped_before_its_compile_submits_it_lets_go_of_the_slots_it_reserved() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a list dropped before its compile submits it: no GPU — skipping");
        return;
    };
    let helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let draws = [("dropped-first", 70), ("dropped-second", 190)];

    let submissions = sandbox
        .escalate(|full| {
            let (lists, _targets) =
                two_draws_into_targets_of_their_own(full, &helper, &kernel_id, draws)?;
            let host = full.host_inner();
            for bound in &lists {
                drop(host.prepare_the_lowered_passes_to_submit_with_others(
                    host.lower_the_pass_list(bound)?,
                    None,
                ));
            }
            submit_together_and_wait_for_each(full, &lists.iter().collect::<Vec<_>>())
        })
        .expect("the lists of the next compile run");

    assert!(submissions[0].is_some(), "the first list submits");
    assert_eq!(
        submissions[0], submissions[1],
        "the next compile's lists find both slots free and go to the queue together"
    );
    for (surface_id, _) in draws {
        sandbox.host_inner().unregister_texture(surface_id);
    }
}

/// The recorders of a compile's lists, submitted with each other and waited
/// out, are taken again for the next compile's lists: preparing them counts
/// no host wait on GPU work, since the submission each recorder made has
/// completed.
///
/// Red with a recorder waiting out a submission made with others counted
/// without first reading whether it completed: preparing the next lists
/// counts a wait for each.
#[test]
fn a_recorder_whose_submission_with_others_completed_records_again_counting_no_wait() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a recorder taken again once its submission completed: no GPU — skipping");
        return;
    };
    let helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let draws = [("taken-again-first", 90), ("taken-again-second", 210)];

    let waited_while_preparing = sandbox
        .escalate(|full| {
            let (lists, _targets) =
                two_draws_into_targets_of_their_own(full, &helper, &kernel_id, draws)?;
            let lists: Vec<_> = lists.iter().collect();
            let host = full.host_inner();
            submit_together_and_wait_for_each(full, &lists)?;
            let waits_before = host.counted_host_waits_on_gpu_work_count();
            let mut prepared = Vec::new();
            for bound in &lists {
                prepared.push(host.prepare_the_lowered_passes_to_submit_with_others(
                    host.lower_the_pass_list(bound)?,
                    None,
                ));
            }
            let waited_while_preparing = host.counted_host_waits_on_gpu_work_count() - waits_before;
            for list in host.submit_the_pass_lists_prepared_together(prepared) {
                host.wait_for_the_pass_list(list.in_flight?)?;
            }
            Ok(waited_while_preparing)
        })
        .expect("both compiles' lists run");

    assert_eq!(
        waited_while_preparing, 0,
        "a recorder whose submission completed is taken again without a wait"
    );
    for (surface_id, _) in draws {
        sandbox.host_inner().unregister_texture(surface_id);
    }
}

/// Two nodes' lists submitted together are each recorded under its own node, whichever thread
/// submits them.
#[test]
fn lists_submitted_together_are_each_recorded_under_the_node_that_prepared_it() {
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let recordings = recordings_saved_in(directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let nodes = ["left", "right"];
    for node in nodes {
        recorder.row_of_the_node(&node.into(), None, node);
    }
    let sandbox =
        GpuContextLimitedAccess::new(a_gpu_sandbox().host_inner().view_for_one_loaded_project(
            LoadedProjectTag::numbered_for_a_test(1),
            None,
            directory.path(),
            recorder,
        ));
    let helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .expect("a recording starts");
    sandbox
        .escalate(|full| {
            let host = full.host_inner();
            let mut targets = Vec::new();
            let mut lists = Vec::new();
            for node in nodes {
                targets.push(a_target(full, node)?);
                lists.push(a_draw_of_the_shade(
                    full,
                    &helper,
                    &kernel_id,
                    node,
                    40,
                    LoadOp::Clear(ClearValue::Color([0.0; 4])),
                    None,
                )?);
            }
            let mut prepared = Vec::new();
            for (node, bound) in nodes.iter().zip(&lists) {
                let lowered = host.lower_the_pass_list(bound)?;
                prepared.push(naming_whose_work_this_thread_submits(
                    host.recorder_of_its_project(),
                    || vec![((*node).to_owned(), None)],
                    || host.prepare_the_lowered_passes_to_submit_with_others(lowered, None),
                ));
            }
            for list in host.submit_the_pass_lists_prepared_together(prepared) {
                host.wait_for_the_pass_list(list.in_flight?)?;
            }
            Ok(())
        })
        .expect("the lists run");
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .expect("the recording is saved");
    let slices = slices_of_the_file_at(&saved.path);
    let mut passes: Vec<_> = slices
        .iter()
        .filter(|slice| slice.track_name == "graphics card")
        .map(|pass| (pass.under_the_track.as_deref().unwrap(), pass.name.as_str()))
        .collect();
    passes.sort_unstable();
    if the_card_tells_when_a_pass_ran(&sandbox) {
        assert_eq!(passes, [("left", "left in 40"), ("right", "right in 40")]);
    }
}
