// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of draws: one recording in which a later pass reads what an
//! earlier one rendered, and the batches refused whole before anything runs.

use crate::core::compiler::compiler_ops::subprocess_escalate::registered_texture_readback_test_fixture::A_TEST_READBACK_WAITS_AT_MOST_NS;
use super::graphics_draw_rendering_and_synchronization_tests::{
    registered_draw_source_and_target, sampled_pass_draw_req,
};
use super::*;

/// The seed inverted, then halved: what the second pass of the two-pass
/// batch paints, each channel within one step of unorm8 rounding.
const INVERTED_THEN_HALVED_RGBA: [u8; 4] = [122, 117, 112, 255];

/// A 64×64 texture both passes of a batch can name: the first renders into
/// it and the second samples it.
fn registered_intermediate(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let intermediate = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING),
            )?;
            full.register_texture(surface_id, intermediate.texture().clone());
            Ok(intermediate)
        })
        .expect("an intermediate texture")
}

/// Fill `texture`, registered as `surface_id`, with [`SEED_RGBA`].
pub(super) fn seed(
    sandbox: &GpuContextLimitedAccess,
    texture: &crate::core::rhi::Texture,
    surface_id: &str,
) {
    sandbox
        .escalate(|full| {
            let (_pool_id, seed_buffer) = full.acquire_pixel_buffer(64, 64, PixelFormat::Rgba32)?;
            let plane = seed_buffer.buffer_ref().plane_base_address(0);
            unsafe {
                for pixel in 0..(64 * 64) {
                    std::ptr::copy_nonoverlapping(SEED_RGBA.as_ptr(), plane.add(pixel * 4), 4);
                }
            }
            full.copy_pixel_buffer_to_texture(&seed_buffer, texture, surface_id, 64, 64)
        })
        .expect("the source is seeded");
}

/// The layout the engine's record holds for `surface_id`.
fn published_layout(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> streamlib_consumer_rhi::VulkanLayout {
    sandbox
        .escalate(|full| {
            Ok(full
                .resolve_texture_registration_by_surface_id(surface_id, None, 64, 64)?
                .current_layout())
        })
        .expect("the surface still resolves")
}

/// How many validation errors the device's messenger has seen; `None` where
/// no validation layer is installed.
fn validation_error_count(sandbox: &GpuContextLimitedAccess) -> Option<usize> {
    sandbox
        .host_inner()
        .device()
        .inner
        .validation_layer_message_counts()
        .map(|counts| counts.error_count)
}

/// The invert kernel and the halve kernel, registered under `prefix`.
fn the_two_pass_kernels(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    prefix: &str,
) -> (String, String) {
    let inverting = register_graphics_kernel_or_panic(
        sandbox,
        registry,
        register_from_slang(
            &format!("{prefix}-invert"),
            INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
        ),
    )
    .handle_id;
    let halving = register_graphics_kernel_or_panic(
        sandbox,
        registry,
        register_from_slang(
            &format!("{prefix}-halve"),
            HALVE_SAMPLED_INPUT_FRAGMENT_SLANG,
        ),
    )
    .handle_id;
    (inverting, halving)
}

/// Two passes in one batch, the second sampling what the first rendered: the
/// second reads the first's pixels, not the cleared or stale contents of the
/// intermediate, so the barrier between the passes inside the one command
/// buffer carried the first pass's writes to the second pass's reads. Each
/// target's layout is published as the recording left it, and the response
/// says how long the GPU spent on each pass.
#[test]
fn a_later_draw_in_a_batch_reads_what_an_earlier_draw_rendered() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_later_draw_in_a_batch_reads_what_an_earlier_draw_rendered: no GPU — skipping");
        return;
    };
    let validation_counts_before = validation_error_count(&sandbox);
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-invert", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let halving = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-halve", HALVE_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let (source, target) =
        registered_draw_source_and_target(&sandbox, "batch-source", "batch-target");
    let intermediate = registered_intermediate(&sandbox, "batch-intermediate");
    seed(&sandbox, source.texture(), "batch-source");

    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-two-passes",
            vec![
                sampled_pass_draw_req("", &inverting, "batch-source", "batch-intermediate"),
                sampled_pass_draw_req("", &halving, "batch-intermediate", "batch-target"),
            ],
        ),
    )
    .expect("must produce a response");
    match response {
        EscalateResponse::Ok(ok) => {
            assert_eq!(ok.request_id, "run-two-passes");
            let cpu_time_through_the_submit = ok
                .cpu_ms_through_the_submit
                .expect("the CPU's time up to the submit is always measured");
            let waited = ok
                .gpu_wait_ms
                .expect("the wait on the GPU is always measured");
            // Host clocks: a paused test thread may stretch them, so no upper bound.
            for (what, ms) in [
                ("CPU through the submit", cpu_time_through_the_submit),
                ("GPU wait", waited),
            ] {
                assert!(ms.is_finite() && ms >= 0.0, "{what}: {ms} ms");
            }
            // A queue may write no timestamps, which leaves the times out.
            if let Some(times) = &gpu_times_a_later_reply_carries_for(&sandbox, &registry, &ok)
                .gpu_time_of_each_draw_ms
            {
                assert_eq!(times.len(), 2, "one GPU time per draw: {times:?}");
                assert!(
                    times
                        .iter()
                        .all(|ms| ms.is_finite() && *ms >= 0.0 && *ms < 1000.0),
                    "each pass takes the GPU well under a second: {times:?}"
                );
            }
        }
        other => panic!("the batch failed: {other:?}"),
    }

    assert_eq!(
        published_layout(&sandbox, "batch-intermediate"),
        streamlib_consumer_rhi::VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        "the intermediate ends the recording sampled by the second pass"
    );
    assert_eq!(
        published_layout(&sandbox, "batch-target"),
        streamlib_consumer_rhi::VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        "the last pass's target ends the recording as its color attachment"
    );

    let rendered = sandbox
        .escalate(|full| {
            let readback =
                full.create_texture_readback("batch-readback", 64, 64, TextureFormat::Rgba8Unorm)?;
            let ticket = readback.submit(
                target.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback
                .wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?
                .to_vec())
        })
        .expect("the target reads back");
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        for (channel, (got, want)) in pixel.iter().zip(INVERTED_THEN_HALVED_RGBA).enumerate() {
            assert!(
                got.abs_diff(want) <= 1,
                "pixel {pixel_index} channel {channel} is {got}, want {want}: the second pass \
                 must read the first pass's inverted seed: {pixel:?}"
            );
        }
    }
    drop((source, target, intermediate));
    if let Some(before) = validation_counts_before {
        assert_eq!(
            validation_error_count(&sandbox),
            Some(before),
            "the two-pass batch raised a validation error: under synchronization validation, \
             a missing or mis-scoped barrier between the passes"
        );
    }
}

/// One kernel drawn twice through one descriptor set would have its second
/// draw's bindings staged over the first's before either ran, so the batch is
/// refused by name and nothing is drawn: the target keeps the layout it
/// arrived in.
#[test]
fn a_batch_drawing_one_kernel_twice_through_one_set_is_refused_and_draws_nothing() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!(
            "a_batch_drawing_one_kernel_twice_through_one_set_is_refused_and_draws_nothing: no GPU — skipping"
        );
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-twice", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let held = registered_draw_source_and_target(&sandbox, "twice-source", "twice-target");
    let intermediate = registered_intermediate(&sandbox, "twice-intermediate");
    let target_layout_before = published_layout(&sandbox, "twice-target");

    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-twice",
            vec![
                sampled_pass_draw_req("", &inverting, "twice-source", "twice-intermediate"),
                sampled_pass_draw_req("", &inverting, "twice-intermediate", "twice-target"),
            ],
        ),
    )
    .expect("must produce a response");
    let message = match response {
        EscalateResponse::Err(err) => err.message,
        other => {
            panic!("a batch drawing one kernel twice through one set must be refused: {other:?}")
        }
    };
    assert!(
        message.contains("draw 1 of this batch draws the kernel draw 0 already draws"),
        "{message}"
    );
    assert_eq!(
        published_layout(&sandbox, "twice-target"),
        target_layout_before,
        "a refused batch draws nothing, so no target's layout moves"
    );
    drop((held, intermediate));
}

/// One kernel drawn twice in one batch, each draw through its own descriptor
/// set, draws each with its own bindings: inverting the seed and then
/// inverting the first draw's result gives the seed back, which only holds when
/// the second draw samples the intermediate the first wrote rather than the
/// first draw's source.
///
/// Fail-without-fix: refuse a kernel's second draw in a batch and the response
/// is an error; stage both draws in one set and the target is the inverted seed.
#[test]
fn one_kernel_drawn_twice_in_a_batch_through_two_sets_draws_each_with_its_own_bindings() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("one_kernel_drawn_twice_in_a_batch_through_two_sets: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-two-sets", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let (source, target) =
        registered_draw_source_and_target(&sandbox, "two-sets-source", "two-sets-target");
    let intermediate = registered_intermediate(&sandbox, "two-sets-intermediate");
    seed(&sandbox, source.texture(), "two-sets-source");
    let first = sampled_pass_draw_req("", &inverting, "two-sets-source", "two-sets-intermediate");
    let mut second =
        sampled_pass_draw_req("", &inverting, "two-sets-intermediate", "two-sets-target");
    second.frame_index = 1;

    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of("run-two-sets", vec![first, second]),
    )
    .expect("must produce a response");
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "one kernel drawn through two sets is drawn: {response:?}"
    );

    let rendered = sandbox
        .escalate(|full| {
            let readback = full.create_texture_readback(
                "two-sets-readback",
                64,
                64,
                TextureFormat::Rgba8Unorm,
            )?;
            let ticket = readback.submit(
                target.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback
                .wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?
                .to_vec())
        })
        .expect("the target reads back");
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        for (channel, (got, want)) in pixel.iter().zip(SEED_RGBA).enumerate() {
            assert!(
                got.abs_diff(want) <= 1,
                "pixel {pixel_index} channel {channel} is {got}, want {want}: the second draw \
                 must invert what the first drew: {pixel:?}"
            );
        }
    }
    drop((source, target, intermediate));
}

/// A draw numbered past the slots of its kernel's ring is refused by name.
#[test]
fn a_draw_numbered_past_the_kernels_ring_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_through_a_set_past_the_kernels_ring: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-past-ring", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let held = registered_draw_source_and_target(&sandbox, "past-source", "past-target");
    let mut past = sampled_pass_draw_req("", &inverting, "past-source", "past-target");
    past.frame_index = 2;
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of("run-past-ring", vec![past]),
    )
    .expect("must produce a response");
    let message = match response {
        EscalateResponse::Err(err) => err.message,
        other => panic!("a draw numbered past the ring must be refused: {other:?}"),
    };
    assert!(
        message.contains("numbered draw 2 of its kernel, and the kernel holds 2 slots"),
        "{message}"
    );
    drop(held);
}

/// A batch whose second draw adds a binding the shaders do not declare is
/// refused naming that draw, before the first draw records: its target keeps
/// the layout it arrived in.
#[test]
fn a_batch_with_one_bad_draw_is_refused_whole_naming_the_draw() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_batch_with_one_bad_draw_is_refused_whole: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-bad-a", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let halving = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-bad-b", HALVE_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let held = registered_draw_source_and_target(&sandbox, "bad-source", "bad-target");
    let intermediate = registered_intermediate(&sandbox, "bad-intermediate");
    let intermediate_layout_before = published_layout(&sandbox, "bad-intermediate");

    let mut bad = sampled_pass_draw_req("", &halving, "bad-intermediate", "bad-target");
    let mut undeclared = bad.bindings[0].clone();
    undeclared.name = "not_a_declared_binding".to_string();
    bad.bindings.push(undeclared);
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-bad",
            vec![
                sampled_pass_draw_req("", &inverting, "bad-source", "bad-intermediate"),
                bad,
            ],
        ),
    )
    .expect("must produce a response");
    let message = match response {
        EscalateResponse::Err(err) => err.message,
        other => panic!("a batch with a bad draw must be refused: {other:?}"),
    };
    assert!(
        message.contains("draw 1 of this batch")
            && message.contains("`not_a_declared_binding` is not one this kernel declares"),
        "{message}"
    );
    assert_eq!(
        published_layout(&sandbox, "bad-intermediate"),
        intermediate_layout_before,
        "the first draw never recorded, so its target's layout did not move"
    );
    drop((held, intermediate));
}

/// The reason the op exists, counted rather than timed: two draws batched cost
/// one submission where the same two draws as separate ops cost one each, and
/// neither waits on the GPU before its reply, the pictures they draw each
/// naming its readers the completion value to wait for, as a node's output
/// pool slots do. Both arms run on the same device in the same test.
#[cfg(target_os = "linux")]
#[test]
fn a_batch_costs_one_submission_and_no_wait_where_separate_draws_cost_one_submission_each() {
    use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_batch_costs_one_submission_and_no_wait: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    // A slot for every draw of each kernel the test sends, so no batch waits
    // for one to free on a slower device: a kernel's ring bounds its draws in
    // flight on its own.
    let through_every_slot = |label: &str, fragment_source: &str| {
        let mut registration = register_from_slang(label, fragment_source);
        registration.descriptor_sets_in_flight = 8;
        register_graphics_kernel_or_panic(&sandbox, &registry, registration).handle_id
    };
    let inverting = through_every_slot("reg-counted-invert", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG);
    let halving = through_every_slot("reg-counted-halve", HALVE_SAMPLED_INPUT_FRAGMENT_SLANG);
    let held = registered_draw_source_and_target(&sandbox, "counted-source", "counted-unread");
    let intermediate = picture_whose_writes_signal(&sandbox, "counted-intermediate");
    let target = picture_whose_writes_signal(&sandbox, "counted-target");
    let the_two_draws = || {
        vec![
            sampled_pass_draw_req("", &inverting, "counted-source", "counted-intermediate"),
            sampled_pass_draw_req("", &halving, "counted-intermediate", "counted-target"),
        ]
    };
    let host = sandbox.host_inner();

    // Measured on the second run: a per-frame claim is about the steady
    // state, and the first batch on a fresh context also builds the recorder.
    let (mut batched_submissions, mut batched_waits) = (0, 0);
    for run in 0..2 {
        let (submissions_before, waits_before) = (
            host.queue_submission_count(),
            host.counted_host_waits_on_gpu_work_count(),
        );
        let response = handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            batch_of(&format!("counted-{run}"), the_two_draws()),
        )
        .expect("must produce a response");
        assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
        batched_submissions = host.queue_submission_count() - submissions_before;
        batched_waits = host.counted_host_waits_on_gpu_work_count() - waits_before;
    }
    assert_eq!(
        batched_submissions, 1,
        "two batched draws go out as one command buffer"
    );
    assert_eq!(
        batched_waits, 0,
        "and the batch is answered once the queue has it, waiting on the GPU for nothing"
    );

    let (submissions_before, waits_before) = (
        host.queue_submission_count(),
        host.counted_host_waits_on_gpu_work_count(),
    );
    for (index, mut run) in the_two_draws().into_iter().enumerate() {
        run.request_id = format!("separate-{index}");
        let response = draw(&sandbox, &registry, run);
        assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
    }
    assert_eq!(
        host.queue_submission_count() - submissions_before,
        2,
        "each separate draw is a batch of one, so two cost two submissions; zero would mean \
         the counter is not counting and the batched assertion proves nothing"
    );
    assert_eq!(
        host.counted_host_waits_on_gpu_work_count() - waits_before,
        0,
        "and neither waits on the GPU"
    );
    drop((held, intermediate, target));
}

/// A refusal raised while the batch records, after an earlier draw is already
/// in the command buffer, names the draw, submits nothing, and leaves the
/// recorder fit for the next batch: a depth target on a kernel whose pipeline
/// declares no depth attachment is only found when its pass records.
#[test]
fn a_draw_refused_while_recording_aborts_the_batch_and_the_next_batch_draws() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_refused_while_recording: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (inverting, halving) = the_two_pass_kernels(&sandbox, &registry, "reg-aborted");
    let held = registered_draw_source_and_target(&sandbox, "aborted-source", "aborted-target");
    let intermediate = registered_intermediate(&sandbox, "aborted-intermediate");
    let depth = registered_color_and_depth_targets(
        &sandbox,
        "aborted-unused-color",
        "aborted-depth",
        64,
        64,
    );
    seed(&sandbox, held.0.texture(), "aborted-source");
    let intermediate_layout_before = published_layout(&sandbox, "aborted-intermediate");
    let submissions_before = sandbox.host_inner().queue_submission_count();

    let mut refused = sampled_pass_draw_req("", &halving, "aborted-intermediate", "aborted-target");
    refused.depth_target_uuid = Some("aborted-depth".to_string());
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-aborted",
            vec![
                sampled_pass_draw_req("", &inverting, "aborted-source", "aborted-intermediate"),
                refused,
            ],
        ),
    )
    .expect("must produce a response");
    let message = match response {
        EscalateResponse::Err(err) => err.message,
        other => {
            panic!("a depth target on a kernel with no depth attachment must be refused: {other:?}")
        }
    };
    assert!(
        message.contains("draw 1 of this batch")
            && message.contains("declares no depth attachment"),
        "{message}"
    );
    assert_eq!(
        sandbox.host_inner().queue_submission_count(),
        submissions_before,
        "an aborted recording is never submitted"
    );
    assert_eq!(
        published_layout(&sandbox, "aborted-intermediate"),
        intermediate_layout_before,
        "draw 0 recorded but never ran, so its target's layout did not move"
    );

    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-after-the-abort",
            vec![
                sampled_pass_draw_req("", &inverting, "aborted-source", "aborted-intermediate"),
                sampled_pass_draw_req("", &halving, "aborted-intermediate", "aborted-target"),
            ],
        ),
    )
    .expect("must produce a response");
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the recorder recovers from the aborted recording: {response:?}"
    );
    drop((held, intermediate, depth));
}

/// A 64×64 texture registered as `surface_id` with `usage`.
fn registered_texture_with(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    usage: TextureUsages,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm).with_usage(usage),
            )?;
            full.register_texture(surface_id, texture.texture().clone());
            Ok(texture)
        })
        .expect("a registered texture")
}

/// A copy a batch records after its draws reads what the draws rendered, in
/// the same submission: the destination holds the inverted seed, though its
/// source was never written before the batch, and its layout is published as
/// the copy left it.
#[test]
fn a_copy_after_a_batchs_draws_copies_what_they_rendered() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_copy_after_a_batchs_draws_copies_what_they_rendered: no GPU — skipping");
        return;
    };
    let validation_counts_before = validation_error_count(&sandbox);
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-copy-invert", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let (source, unused_target) =
        registered_draw_source_and_target(&sandbox, "copy-batch-source", "copy-batch-unused");
    seed(&sandbox, source.texture(), "copy-batch-source");
    let drawn = registered_texture_with(
        &sandbox,
        "copy-batch-drawn",
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
    );
    let copied = registered_texture_with(
        &sandbox,
        "copy-batch-copied",
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::COPY_SRC,
    );

    let mut request = batch_of(
        "run-then-copy",
        vec![sampled_pass_draw_req(
            "",
            &inverting,
            "copy-batch-source",
            "copy-batch-drawn",
        )],
    );
    if let EscalateRequest::RunGraphicsDrawBatch(batch) = &mut request {
        batch
            .copies_after_the_draws
            .push(EscalateRequestGraphicsBatchCopy {
                source_surface_id: "copy-batch-drawn".to_string(),
                destination_surface_id: "copy-batch-copied".to_string(),
            });
    }
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        request,
    )
    .expect("must produce a response");
    match response {
        EscalateResponse::Ok(ok) => {
            if let Some(times) = &gpu_times_a_later_reply_carries_for(&sandbox, &registry, &ok)
                .gpu_time_of_each_draw_ms
            {
                assert_eq!(
                    times.len(),
                    1,
                    "one GPU time per draw, none for the copy: {times:?}"
                );
            }
        }
        other => panic!("the batch failed: {other:?}"),
    }
    assert_eq!(
        published_layout(&sandbox, "copy-batch-copied"),
        streamlib_consumer_rhi::VulkanLayout::GENERAL,
        "the copy's destination ends the recording where a copy settles it"
    );

    // A pass sampling the copy halves it into the target, which reads back.
    let halving = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-batch-copy-halve", HALVE_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "sample-the-copy",
            vec![sampled_pass_draw_req(
                "",
                &halving,
                "copy-batch-copied",
                "copy-batch-unused",
            )],
        ),
    )
    .expect("must produce a response");
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "sampling the copy failed: {response:?}"
    );
    let rendered = sandbox
        .escalate(|full| {
            let readback = full.create_texture_readback(
                "copy-batch-readback",
                64,
                64,
                TextureFormat::Rgba8Unorm,
            )?;
            let ticket = readback.submit(
                unused_target.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback
                .wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?
                .to_vec())
        })
        .expect("the target reads back");
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        for (channel, (got, want)) in pixel.iter().zip(INVERTED_THEN_HALVED_RGBA).enumerate() {
            assert!(
                got.abs_diff(want) <= 1,
                "pixel {pixel_index} channel {channel} is {got}, want {want}: the copy must hold \
                 what the draw rendered: {pixel:?}"
            );
        }
    }
    drop((source, unused_target, drawn, copied));
    if let Some(before) = validation_counts_before {
        assert_eq!(
            validation_error_count(&sandbox),
            Some(before),
            "the draw-then-copy batch raised a validation error: a missing or mis-scoped barrier \
             between the draw and the copy"
        );
    }
}

/// A copy a batch records before its draws lands before they read it: the
/// draw samples the copied seed, not the copy's destination as it arrived.
#[test]
fn a_draw_in_a_batch_reads_what_a_copy_before_the_draws_wrote() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_in_a_batch_reads_what_a_copy_before_the_draws_wrote: no GPU — skipping");
        return;
    };
    let validation_counts_before = validation_error_count(&sandbox);
    let registry = EscalateHandleRegistry::new();
    let halving = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang(
            "reg-batch-copy-before-halve",
            HALVE_SAMPLED_INPUT_FRAGMENT_SLANG,
        ),
    )
    .handle_id;
    let (unused_source, target) =
        registered_draw_source_and_target(&sandbox, "copy-before-unused", "copy-before-target");
    let source = registered_texture_with(
        &sandbox,
        "copy-before-source",
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
    );
    seed(&sandbox, source.texture(), "copy-before-source");
    let landing = registered_texture_with(
        &sandbox,
        "copy-before-landing",
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
    );

    let mut request = batch_of(
        "copy-then-draw",
        vec![sampled_pass_draw_req(
            "",
            &halving,
            "copy-before-landing",
            "copy-before-target",
        )],
    );
    if let EscalateRequest::RunGraphicsDrawBatch(batch) = &mut request {
        batch
            .copies_before_the_draws
            .push(EscalateRequestGraphicsBatchCopy {
                source_surface_id: "copy-before-source".to_string(),
                destination_surface_id: "copy-before-landing".to_string(),
            });
    }
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        request,
    )
    .expect("must produce a response");
    match &response {
        EscalateResponse::Ok(ok) => {
            if let Some(times) = &gpu_times_a_later_reply_carries_for(&sandbox, &registry, ok)
                .gpu_time_of_each_draw_ms
            {
                assert_eq!(times.len(), 1, "one GPU time for the one draw: {times:?}");
            }
        }
        other => panic!("the batch failed: {other:?}"),
    }

    let rendered = sandbox
        .escalate(|full| {
            let readback = full.create_texture_readback(
                "copy-before-readback",
                64,
                64,
                TextureFormat::Rgba8Unorm,
            )?;
            let ticket = readback.submit(
                target.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback
                .wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?
                .to_vec())
        })
        .expect("the target reads back");
    let halved_seed = SEED_RGBA.map(|channel| channel / 2);
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        for (channel, (got, want)) in pixel[..3].iter().zip(&halved_seed[..3]).enumerate() {
            assert!(
                got.abs_diff(*want) <= 1,
                "pixel {pixel_index} channel {channel} is {got}, want {want}: the draw must read \
                 the copied seed: {pixel:?}"
            );
        }
    }
    drop((unused_source, source, target, landing));
    if let Some(before) = validation_counts_before {
        assert_eq!(
            validation_error_count(&sandbox),
            Some(before),
            "the copy-then-draw batch raised a validation error: a missing or mis-scoped barrier \
             between the copy and the draw"
        );
    }
}

/// A batch whose copy reads a surface nothing has written, before the batch
/// or in it, is refused whole, naming the surface: a draw sampling it moves
/// its layout, and is no write. On macOS an untracked surface reads as
/// GENERAL, since an IOSurface may hold pixels the CPU or Metal wrote.
#[test]
#[cfg(not(target_os = "macos"))]
fn a_batch_copy_of_a_surface_nothing_wrote_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_batch_copy_of_a_surface_nothing_wrote_is_refused: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let unwritten = registered_texture_with(
        &sandbox,
        "copy-unwritten-source",
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
    );
    let destination = registered_texture_with(
        &sandbox,
        "copy-unwritten-destination",
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
    );
    let halving = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang(
            "reg-batch-copy-unwritten-halve",
            HALVE_SAMPLED_INPUT_FRAGMENT_SLANG,
        ),
    )
    .handle_id;
    let (unused_source, target) = registered_draw_source_and_target(
        &sandbox,
        "copy-unwritten-unused",
        "copy-unwritten-target",
    );
    // The draw samples the unwritten surface, which moves its layout and writes nothing.
    let mut request = batch_of(
        "copy-nothing",
        vec![sampled_pass_draw_req(
            "",
            &halving,
            "copy-unwritten-source",
            "copy-unwritten-target",
        )],
    );
    if let EscalateRequest::RunGraphicsDrawBatch(batch) = &mut request {
        batch
            .copies_after_the_draws
            .push(EscalateRequestGraphicsBatchCopy {
                source_surface_id: "copy-unwritten-source".to_string(),
                destination_surface_id: "copy-unwritten-destination".to_string(),
            });
    }
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        request,
    )
    .expect("must produce a response");
    match response {
        EscalateResponse::Err(refusal) => assert!(
            refusal.message.contains("copy-unwritten-source")
                && refusal.message.contains("never been written"),
            "the refusal names the unwritten source: {}",
            refusal.message
        ),
        other => panic!("a copy of an unwritten surface was run: {other:?}"),
    }
    assert_eq!(
        published_layout(&sandbox, "copy-unwritten-destination"),
        streamlib_consumer_rhi::VulkanLayout::UNDEFINED,
        "nothing was recorded, so the destination keeps the layout it arrived in"
    );
    drop((unwritten, destination, unused_source, target));
}
