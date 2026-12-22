// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pass lists of one compile that are not submitted with the rest of it:
//! one left until the rest are, for a ring slot another list reserved or for a
//! context submitting under a lock of its own, and one refused.

use super::concurrent_helper_draw_batch_tests::{SIDE, red_of_every_pixel, the_shaded_kernel};
use super::pass_lists_of_one_compile_submitted_together_tests::{
    a_draw_of_the_shade, a_target, prepare_each_then_submit_together,
};
use super::*;
use crate::core::Result;
use crate::core::context::TextureAccessLeft;
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, LoadOp, PassDeclaration, PassKind, PassStages, ResourceAccess,
};
use crate::core::context::{
    BoundResource, GpuContextFullAccess, OneOffAcquisitionCountedForItsNode,
    PassListBoundForOneSubmission, PooledTextureHandle,
};
use crate::core::rhi::ScissorRect;

const CLEARED: LoadOp = LoadOp::Clear(ClearValue::Color([0.0; 4]));

/// A target copied into, registered as `surface_id`, never written.
fn a_copy_s_destination(
    full: &GpuContextFullAccess,
    surface_id: &str,
) -> Result<OneOffAcquisitionCountedForItsNode<PooledTextureHandle>> {
    let destination = full.acquire_texture(
        &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
            .with_usage(TextureUsages::COPY_DST | TextureUsages::COPY_SRC),
    )?;
    full.register_texture_left_as(
        surface_id,
        destination.texture().clone(),
        TextureAccessLeft::never_written(),
    );
    Ok(destination)
}

/// One copy of the texture registered as `source_id` into the one registered
/// as `destination_id`, which runs no kernel: bound, ready to lower.
fn a_copy_between(
    full: &GpuContextFullAccess,
    source_id: &str,
    destination_id: &str,
) -> Result<PassListBoundForOneSubmission> {
    let mut bound = PassListBoundForOneSubmission::default();
    let mut side = |surface_id: &str, usage| -> Result<ResourceAccess> {
        let registration =
            full.resolve_texture_registration_by_surface_id(surface_id, None, 0, 0)?;
        let resource =
            bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration));
        Ok(ResourceAccess::of(resource, usage, PassStages::TRANSFER))
    };
    let accesses = vec![
        side(source_id, AccessUsage::TransferSource)?,
        side(destination_id, AccessUsage::TransferDestination)?,
    ];
    bound.push(PassDeclaration {
        name: format!("{source_id} into {destination_id}"),
        kind: PassKind::Copy,
        accesses,
    })?;
    Ok(bound)
}

fn assert_every_pixel_is_red_by(
    sandbox: &GpuContextLimitedAccess,
    target: &PooledTextureHandle,
    red: u8,
    why: &str,
) {
    let reds = red_of_every_pixel(sandbox, target);
    assert!(reds.iter().all(|drawn| *drawn == red), "{why}: {reds:?}");
}

/// Three lists drawing one helper's kernel, whose ring holds two slots, in a
/// compile whose submission is refused: the first two are refused with it, and
/// the third, left until the rest are submitted and so in no part of it, still
/// draws its shade.
///
/// Fail-without-fix: refuse every list with the submission, and the third is
/// refused for a submission it was not in.
#[test]
fn a_refused_submission_leaves_a_list_left_out_of_it_to_run() {
    let sandbox = a_gpu_sandbox();
    let helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let draws = [("refused-1", 30), ("refused-2", 130), ("left-out", 230)];

    let (refusals, target) = sandbox
        .escalate(|full| {
            let mut targets = Vec::new();
            let mut lists = Vec::new();
            for (surface_id, red) in draws {
                targets.push(a_target(full, surface_id)?);
                lists.push(a_draw_of_the_shade(
                    full, &helper, &kernel_id, surface_id, red, CLEARED, None,
                )?);
            }
            full.host_inner()
                .refuse_the_next_submission_of_lists_together();
            let mut submitted =
                prepare_each_then_submit_together(full, &lists.iter().collect::<Vec<_>>())?;
            let left_out = submitted.pop().expect("three lists are answered");
            full.host_inner()
                .wait_for_the_pass_list(left_out.in_flight?)?;
            let refusals: Vec<Option<String>> = submitted
                .into_iter()
                .map(|list| list.in_flight.err().map(|refusal| refusal.to_string()))
                .collect();
            Ok((refusals, targets.pop().expect("three targets")))
        })
        .expect("the list left out of the refused submission runs");

    assert_eq!(refusals.len(), 2);
    for refusal in refusals {
        assert!(
            refusal
                .as_deref()
                .is_some_and(|refusal| refusal.contains("a test refused the submission")),
            "a list of the refused submission is refused with it: {refusal:?}"
        );
    }
    assert_every_pixel_is_red_by(&sandbox, &target, 230, "the list left out draws");
}

/// A list prepared on another context, refused there for a source nothing had
/// written, keeps that refusal in the compile it is handed to, though the
/// source is written before the compile submits; the other list draws.
///
/// Fail-without-fix: leave every list of another context until the rest are
/// submitted, refused or not, and the refused one runs.
#[test]
fn a_list_of_another_context_already_refused_keeps_its_refusal() {
    let (sandbox, other_sandbox) = (a_gpu_sandbox(), a_gpu_sandbox());
    let (helper, other_helper) = (EscalateHandleRegistry::new(), EscalateHandleRegistry::new());
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let other_kernel_id = the_shaded_kernel(&other_sandbox, &other_helper);

    let (refusal, target) = sandbox
        .escalate(|full| {
            other_sandbox.escalate(|other_full| {
                let target = a_target(full, "drawn-beside-the-refused")?;
                let _source = a_target(other_full, "written-too-late")?;
                let _copy = a_copy_s_destination(other_full, "never-copied-into")?;
                let draws = a_draw_of_the_shade(
                    full,
                    &helper,
                    &kernel_id,
                    "drawn-beside-the-refused",
                    90,
                    CLEARED,
                    None,
                )?;
                let copies = a_copy_between(other_full, "written-too-late", "never-copied-into")?;
                let writes = a_draw_of_the_shade(
                    other_full,
                    &other_helper,
                    &other_kernel_id,
                    "written-too-late",
                    200,
                    CLEARED,
                    None,
                )?;
                let (host, other_host) = (full.host_inner(), other_full.host_inner());
                let prepared = vec![
                    host.prepare_the_lowered_passes_to_submit_with_others(
                        host.lower_the_pass_list(&draws)?,
                        None,
                    ),
                    other_host.prepare_the_lowered_passes_to_submit_with_others(
                        other_host.lower_the_pass_list(&copies)?,
                        None,
                    ),
                ];
                for written in prepare_each_then_submit_together(other_full, &[&writes])? {
                    other_host.wait_for_the_pass_list(written.in_flight?)?;
                }
                let mut submitted = host.submit_the_pass_lists_prepared_together(prepared);
                let refused = submitted.pop().expect("two lists are answered");
                let drew = submitted.pop().expect("two lists are answered");
                host.wait_for_the_pass_list(drew.in_flight?)?;
                let refusal = refused.in_flight.err().map(|refusal| refusal.to_string());
                Ok((refusal, target))
            })
        })
        .expect("the other list of the compile runs");

    assert!(
        refusal
            .as_deref()
            .is_some_and(|refusal| refusal.contains("has never been written")),
        "the list keeps the refusal it was prepared with: {refusal:?}"
    );
    assert_every_pixel_is_red_by(&sandbox, &target, 90, "the other list draws");
}

/// A list copying a target never written, beside one drawing it: whichever
/// is given first, both go to the queue in one submission and the copy holds
/// what was drawn.
///
/// Fail-without-fix: refuse a list for the state its images were in as it was
/// prepared, and the copy is refused.
#[test]
fn a_list_reading_what_another_of_its_compile_first_writes_runs_with_it() {
    let sandbox = a_gpu_sandbox();
    let helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    for (reader_given_first, drawn_id, copied_id, red) in [
        (false, "first-drawn-ahead", "copied-behind", 70),
        (true, "first-drawn-behind", "copied-ahead", 170),
    ] {
        let (submissions, copied, _drawn) = sandbox
            .escalate(|full| {
                let drawn = a_target(full, drawn_id)?;
                let copied = a_copy_s_destination(full, copied_id)?;
                let draws =
                    a_draw_of_the_shade(full, &helper, &kernel_id, drawn_id, red, CLEARED, None)?;
                let copies = a_copy_between(full, drawn_id, copied_id)?;
                let lists = if reader_given_first {
                    [&copies, &draws]
                } else {
                    [&draws, &copies]
                };
                let mut submissions = Vec::new();
                for list in prepare_each_then_submit_together(full, &lists)? {
                    let in_flight = list.in_flight?;
                    submissions.push(in_flight.submission());
                    full.host_inner().wait_for_the_pass_list(in_flight)?;
                }
                Ok((submissions, copied, drawn))
            })
            .expect("both lists run");
        assert!(submissions[0].is_some(), "the lists are submitted");
        assert_eq!(submissions[0], submissions[1], "in one submission");
        assert_every_pixel_is_red_by(&sandbox, &copied, red, "the copy holds what was drawn");
    }
}

/// Two draws of `helper`'s kernel, each into a target of its own: prepared
/// first, they hold both slots of its ring, and its next list is left until
/// the rest are submitted. The targets are held beside them.
fn two_draws_holding_the_ring(
    full: &GpuContextFullAccess,
    helper: &EscalateHandleRegistry,
    kernel_id: &str,
) -> Result<
    [(
        OneOffAcquisitionCountedForItsNode<PooledTextureHandle>,
        PassListBoundForOneSubmission,
    ); 2],
> {
    let draw_into = |surface_id| -> Result<_> {
        let target = a_target(full, surface_id)?;
        let draws = a_draw_of_the_shade(full, helper, kernel_id, surface_id, 1, CLEARED, None)?;
        Ok((target, draws))
    };
    Ok([draw_into("holds-one-slot")?, draw_into("holds-the-other")?])
}

/// A copy given before the list drawing what it reads, which is left until
/// the rest are submitted: the copy goes after it, and holds the new shade,
/// not the one drawn before the compile.
///
/// Fail-without-fix: let a list left hold no other back, and the copy holds
/// the earlier shade.
#[test]
fn a_list_reading_what_a_list_left_writes_reads_it() {
    let sandbox = a_gpu_sandbox();
    let helper = EscalateHandleRegistry::new();
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let (submissions, copied) = sandbox
        .escalate(|full| {
            let host = full.host_inner();
            let _drawn = a_target(full, "drawn-by-the-left")?;
            let copied = a_copy_s_destination(full, "copied-from-the-left")?;
            let draw_in = |red| {
                a_draw_of_the_shade(
                    full,
                    &helper,
                    &kernel_id,
                    "drawn-by-the-left",
                    red,
                    CLEARED,
                    None,
                )
            };
            for earlier in prepare_each_then_submit_together(full, &[&draw_in(40)?])? {
                host.wait_for_the_pass_list(earlier.in_flight?)?;
            }
            let copies = a_copy_between(full, "drawn-by-the-left", "copied-from-the-left")?;
            let [(_one, holds_one), (_other, holds_the_other)] =
                two_draws_holding_the_ring(full, &helper, &kernel_id)?;
            let left = draw_in(200)?;
            let mut submissions = Vec::new();
            for list in prepare_each_then_submit_together(
                full,
                &[&copies, &holds_one, &holds_the_other, &left],
            )? {
                let in_flight = list.in_flight?;
                submissions.push(in_flight.submission());
                host.wait_for_the_pass_list(in_flight)?;
            }
            Ok((submissions, copied))
        })
        .expect("every list runs");

    assert_eq!(submissions[1], submissions[2], "the rest go together");
    assert_ne!(
        submissions[2], submissions[3],
        "the list left goes on its own"
    );
    assert_every_pixel_is_red_by(&sandbox, &copied, 200, "the copy reads the list left");
}

/// The red of every pixel of a target a list left until the rest are
/// submitted draws in 60, and a list of another helper, given after it, draws
/// in 220, starting as `load` says, over `scissor` where one is named.
fn a_target_drawn_by_a_list_left_then_by_another(
    load: LoadOp,
    scissor: Option<ScissorRect>,
) -> Vec<u8> {
    let sandbox = a_gpu_sandbox();
    let (helper, other_helper) = (EscalateHandleRegistry::new(), EscalateHandleRegistry::new());
    let kernel_id = the_shaded_kernel(&sandbox, &helper);
    let other_kernel_id = the_shaded_kernel(&sandbox, &other_helper);
    let (submissions, target) = sandbox
        .escalate(|full| {
            let target = a_target(full, "drawn-twice")?;
            let [(_one, holds_one), (_other, holds_the_other)] =
                two_draws_holding_the_ring(full, &helper, &kernel_id)?;
            let left =
                a_draw_of_the_shade(full, &helper, &kernel_id, "drawn-twice", 60, CLEARED, None)?;
            let after_it = a_draw_of_the_shade(
                full,
                &other_helper,
                &other_kernel_id,
                "drawn-twice",
                220,
                load,
                scissor,
            )?;
            let mut submissions = Vec::new();
            for list in prepare_each_then_submit_together(
                full,
                &[&holds_one, &holds_the_other, &left, &after_it],
            )? {
                let in_flight = list.in_flight?;
                submissions.push(in_flight.submission());
                full.host_inner().wait_for_the_pass_list(in_flight)?;
            }
            Ok((submissions, target))
        })
        .expect("every list runs");
    assert_eq!(submissions[0], submissions[1], "the rest go together");
    assert_ne!(
        submissions[1], submissions[2],
        "the list left goes on its own"
    );
    red_of_every_pixel(&sandbox, &target)
}

/// Fail-without-fix: let a list left hold no other back, and it draws over
/// what the list given after it drew.
#[test]
fn a_list_given_after_a_list_left_draws_over_it() {
    let reds = a_target_drawn_by_a_list_left_then_by_another(CLEARED, None);
    assert!(reds.iter().all(|red| *red == 220), "{reds:?}");
}

/// A list drawing over the left half of the picture it finds, given after the
/// list left drawing that picture: the right half keeps the picture.
///
/// Fail-without-fix: let a list left hold no other back, and it draws the
/// whole target over the left half.
#[test]
fn a_list_drawing_over_part_of_a_list_left_keeps_the_rest_of_its_picture() {
    let the_left_half = ScissorRect {
        x: 0,
        y: 0,
        width: SIDE / 2,
        height: SIDE,
    };
    let reds = a_target_drawn_by_a_list_left_then_by_another(LoadOp::Load, Some(the_left_half));
    for row in reds.chunks(SIDE as usize) {
        let (over_the_picture, picture) = row.split_at(SIDE as usize / 2);
        assert!(over_the_picture.iter().all(|red| *red == 220), "{row:?}");
        assert!(picture.iter().all(|red| *red == 60), "{row:?}");
    }
}
