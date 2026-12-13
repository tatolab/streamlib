// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Two helpers' batches of graphics draws at once: the second reaches the queue
//! while the first's work is held back on the GPU behind a host timeline the
//! test lets go, unless the first holds every slot of a kernel both draw.
//!
//! Holding the first batch's work back rather than timing it means a second
//! batch slow to reach the queue on a loaded machine reads as the slow batch it
//! is, and never as one that waited for the first's work. Each helper has an
//! escalate registry of its own, as each helper's bridge does; registering the
//! same shaders in both hands both helpers the one cached kernel.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestRunGraphicsDrawUniformBuffer;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// Longest a batch the test expects at the queue may take to reach it.
pub(super) const A_BATCH_REACHES_THE_QUEUE_WITHIN: Duration = Duration::from_secs(30);

/// A fragment stage filling every pixel with `red`/255 in red.
fn solid_red_fragment_slang(red: u8) -> String {
    format!(
        "float4 main(float4 position : SV_Position) : SV_Target {{\n    \
         return float4({red}.0 / 255.0, 0.0, 0.0, 1.0);\n}}\n"
    )
}

/// `SIDE`² color targets registered under `surface_ids`, returned held so no
/// slot is recycled under its registration.
fn registered_color_targets<const COUNT: usize>(
    sandbox: &GpuContextLimitedAccess,
    surface_ids: [&str; COUNT],
) -> Vec<crate::core::context::PooledTextureHandle> {
    sandbox
        .escalate(|full| {
            surface_ids
                .iter()
                .map(|surface_id| {
                    let target = full.host_inner().acquire_texture(
                        &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                            .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
                    )?;
                    full.register_texture(surface_id, target.texture().clone());
                    Ok(target)
                })
                .collect()
        })
        .expect("the color targets")
}

/// One `SIDE`² draw of `kernel_id`, numbered draw `frame_index` of it in its batch, into
/// `surface_id`, as a helper sends it.
fn drawing_into(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    kernel_id: &str,
    frame_index: u32,
    surface_id: &str,
) -> EscalateResponse {
    let mut run = make_run_req(surface_id, kernel_id, surface_id);
    run.wire_draw.frame_index = frame_index;
    run.wire_draw.extent_width = SIDE;
    run.wire_draw.extent_height = SIDE;
    draw(sandbox, registry, run)
}

/// Wait until `sandbox` has submitted `batch_count` batches of graphics draws,
/// failing with `why_it_should_have` after [`A_BATCH_REACHES_THE_QUEUE_WITHIN`].
/// Counted on the context, not the device, which every test in a process
/// shares.
pub(super) fn wait_for_the_batch_count_to_reach(
    sandbox: &GpuContextLimitedAccess,
    batch_count: usize,
    why_it_should_have: &str,
) {
    wait_until(
        || sandbox.host_inner().graphics_batches_submitted() >= batch_count,
        why_it_should_have,
    );
}

/// Wait until `holds`, failing with `why_it_should_have` after
/// [`A_BATCH_REACHES_THE_QUEUE_WITHIN`].
pub(super) fn wait_until(holds: impl Fn() -> bool, why_it_should_have: &str) {
    let gave_up_at = Instant::now() + A_BATCH_REACHES_THE_QUEUE_WITHIN;
    while !holds() {
        assert!(Instant::now() < gave_up_at, "{why_it_should_have}");
        std::thread::yield_now();
    }
}

/// What the second helper's batch must do while the first's work is held back.
#[derive(Clone, Copy, PartialEq)]
enum TheSecondBatch {
    /// Reach the queue while the first's work is held.
    ReachesTheQueueMeanwhile,
    /// Stay away from the queue until the first's work runs.
    WaitsForTheFirst,
}

/// The red of every pixel of `target`.
fn red_of_every_pixel(
    sandbox: &GpuContextLimitedAccess,
    target: &crate::core::context::PooledTextureHandle,
) -> Vec<u8> {
    every_pixel_of(sandbox, target.texture(), SIDE)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[0])
        .collect()
}

/// Draw the first helper's batch held back on the GPU, then the second's, which
/// must do as `the_second_batch` says: one that waits is checked off the queue
/// once the engine reports it went to wait for a free slot, then the first's
/// work is let go.
fn the_second_batch_while_the_first_is_held_back(
    sandbox: &GpuContextLimitedAccess,
    first: impl Fn() -> EscalateResponse + Sync,
    second: impl Fn() -> EscalateResponse + Sync,
    the_second_batch: TheSecondBatch,
) {
    let device = Arc::clone(&sandbox.host_inner().device().inner);
    let gate =
        Arc::new(HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline"));
    sandbox
        .host_inner()
        .hold_the_next_graphics_batch_back_until(Arc::clone(&gate), 1);
    let batches_before = sandbox.host_inner().graphics_batches_submitted();
    let waits_for_a_slot_before = sandbox
        .host_inner()
        .graphics_batches_waiting_for_a_free_slot();
    std::thread::scope(|scope| {
        // Dropped before the scope joins the helpers' threads, a panic included.
        let mut gpu = GpuLetGoOnDrop {
            host_device: &device,
            timeline: &gate,
            let_go: false,
        };
        let first_helper = scope.spawn(&first);
        wait_for_the_batch_count_to_reach(
            sandbox,
            batches_before + 1,
            "the first helper's batch never reached the queue",
        );
        let second_helper = scope.spawn(&second);
        if the_second_batch == TheSecondBatch::WaitsForTheFirst {
            wait_until(
                || {
                    sandbox
                        .host_inner()
                        .graphics_batches_waiting_for_a_free_slot()
                        != waits_for_a_slot_before
                },
                "the second helper's batch never went to wait for a free slot",
            );
            assert_eq!(
                sandbox.host_inner().graphics_batches_submitted(),
                batches_before + 1,
                "the second helper's batch reached the queue drawing through a slot the first's \
                 held work still uses"
            );
            gpu.let_go();
            wait_for_the_batch_count_to_reach(
                sandbox,
                batches_before + 2,
                "the second helper's batch never reached the queue once the first's work ran",
            );
        } else {
            wait_for_the_batch_count_to_reach(
                sandbox,
                batches_before + 2,
                "the second helper's batch never reached the queue while the first's work was \
                 held back: the two serialized on a wait",
            );
            gpu.let_go();
        }
        for (helper, response) in [
            ("second", second_helper.join()),
            ("first", first_helper.join()),
        ] {
            let response = response.expect("a helper's thread");
            assert!(
                matches!(response, EscalateResponse::Ok(_)),
                "the {helper} helper's batch: {response:?}"
            );
        }
    });
}

/// Two helpers' batches of two kernels: the second is submitted while the
/// first's work is held back on the GPU, so both are in flight at once, and
/// each draws its own target. A batch holding one shared lock through its wait
/// would keep the second from the queue until the first's work ran.
#[test]
fn a_second_helpers_batch_is_submitted_while_the_firsts_is_still_on_the_gpu() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("two helpers' batches in flight: no GPU — skipping");
        return;
    };
    let (first_helper, second_helper) =
        (EscalateHandleRegistry::new(), EscalateHandleRegistry::new());
    let kernel_filling = |helper: &EscalateHandleRegistry, red: u8| {
        register_graphics_kernel_or_panic(
            &sandbox,
            helper,
            register_from_slang(
                &format!("in-flight-red-{red}"),
                &solid_red_fragment_slang(red),
            ),
        )
        .handle_id
    };
    let (first_kernel, second_kernel) = (
        kernel_filling(&first_helper, 40),
        kernel_filling(&second_helper, 200),
    );
    let targets = registered_color_targets(&sandbox, ["in-flight-first", "in-flight-second"]);
    // Each target is drawn once first, as a helper does every frame after its first.
    for (helper, kernel_id, surface_id) in [
        (&first_helper, &first_kernel, "in-flight-first"),
        (&second_helper, &second_kernel, "in-flight-second"),
    ] {
        let warm_up = drawing_into(&sandbox, helper, kernel_id, 0, surface_id);
        assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");
    }

    the_second_batch_while_the_first_is_held_back(
        &sandbox,
        || drawing_into(&sandbox, &first_helper, &first_kernel, 0, "in-flight-first"),
        || {
            drawing_into(
                &sandbox,
                &second_helper,
                &second_kernel,
                0,
                "in-flight-second",
            )
        },
        TheSecondBatch::ReachesTheQueueMeanwhile,
    );
    for (target, red) in targets.iter().zip([40, 200]) {
        assert!(
            red_of_every_pixel(&sandbox, target)
                .iter()
                .all(|&drawn| drawn == red),
            "a target does not hold the red its helper drew"
        );
    }
}

/// A fragment stage filling every pixel with the color its `shade` uniform
/// buffer holds, so a draw's color is what was staged on its slot.
const SHADE_FROM_A_UNIFORM_FRAGMENT_SLANG: &str = "\
cbuffer shade
{
    float4 color;
};
float4 main(float4 position : SV_Position) : SV_Target {
    return color;
}
";

/// One `SIDE`² draw of the uniform-shaded kernel `kernel_id` as draw
/// `frame_index` of its batch into `surface_id`, its `shade` holding `red`/255
/// in red.
fn shaded_draw(kernel_id: &str, frame_index: u32, surface_id: &str, red: u8) -> DrawRequest {
    let mut run = make_run_req(surface_id, kernel_id, surface_id);
    run.wire_draw.frame_index = frame_index;
    run.wire_draw.extent_width = SIDE;
    run.wire_draw.extent_height = SIDE;
    let color: Vec<u8> = [f32::from(red) / 255.0, 0.0, 0.0, 1.0]
        .iter()
        .flat_map(|component| component.to_le_bytes())
        .collect();
    run.wire_draw.uniform_buffers = vec![EscalateRequestRunGraphicsDrawUniformBuffer {
        name: "shade".to_string(),
        bytes_hex: hex_of(&color),
    }];
    run
}

/// `draws` as one batch of `helper`'s, answered.
fn drawing_the_batch(
    sandbox: &GpuContextLimitedAccess,
    helper: &EscalateHandleRegistry,
    draws: Vec<DrawRequest>,
) -> EscalateResponse {
    handle_escalate_op(
        sandbox,
        helper,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of("shaded-batch", draws),
    )
    .expect("must produce a response")
}

/// The uniform-shaded kernel registered by `helper`; registered by two
/// helpers, it is the one cached kernel, its ring two slots deep.
fn the_shaded_kernel(sandbox: &GpuContextLimitedAccess, helper: &EscalateHandleRegistry) -> String {
    register_graphics_kernel_or_panic(
        sandbox,
        helper,
        register_from_slang("shade-from-a-uniform", SHADE_FROM_A_UNIFORM_FRAGMENT_SLANG),
    )
    .handle_id
}

/// Two helpers drawing one cached kernel as the first draw of their batches:
/// the second's batch reaches the queue while the first's work, which reads
/// the bindings and uniform buffer staged on its slot, is held back on the
/// GPU, and once that work runs each target holds its own helper's shade. A
/// second batch restaging the first's slot would give the first's draw its
/// shade.
#[test]
fn two_helpers_drawing_one_kernel_as_their_first_draw_are_in_flight_at_once() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("one kernel, one frame index, in flight: no GPU — skipping");
        return;
    };
    let (first_helper, second_helper) =
        (EscalateHandleRegistry::new(), EscalateHandleRegistry::new());
    let (first_kernel, second_kernel) = (
        the_shaded_kernel(&sandbox, &first_helper),
        the_shaded_kernel(&sandbox, &second_helper),
    );
    let targets = registered_color_targets(&sandbox, ["shaded-first", "shaded-second"]);
    for (helper, kernel_id, surface_id) in [
        (&first_helper, &first_kernel, "shaded-first"),
        (&second_helper, &second_kernel, "shaded-second"),
    ] {
        let warm_up = drawing_the_batch(
            &sandbox,
            helper,
            vec![shaded_draw(kernel_id, 0, surface_id, 0)],
        );
        assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");
    }

    the_second_batch_while_the_first_is_held_back(
        &sandbox,
        || {
            drawing_the_batch(
                &sandbox,
                &first_helper,
                vec![shaded_draw(&first_kernel, 0, "shaded-first", 60)],
            )
        },
        || {
            drawing_the_batch(
                &sandbox,
                &second_helper,
                vec![shaded_draw(&second_kernel, 0, "shaded-second", 220)],
            )
        },
        TheSecondBatch::ReachesTheQueueMeanwhile,
    );
    for (target, red) in targets.iter().zip([60, 220]) {
        assert!(
            red_of_every_pixel(&sandbox, target)
                .iter()
                .all(|&drawn| drawn == red),
            "a target does not hold the shade its own helper drew"
        );
    }
}

/// A first helper's batch drawing one cached kernel through every slot of its
/// ring, held back on the GPU: a second helper's batch drawing that kernel
/// finds no free slot and stays away from the queue until the first's work
/// runs, and each target still holds its own helper's shade.
#[test]
fn a_batch_whose_kernel_has_every_slot_in_use_waits_for_one() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("every slot in use: no GPU — skipping");
        return;
    };
    let (first_helper, second_helper) =
        (EscalateHandleRegistry::new(), EscalateHandleRegistry::new());
    let (first_kernel, second_kernel) = (
        the_shaded_kernel(&sandbox, &first_helper),
        the_shaded_kernel(&sandbox, &second_helper),
    );
    let targets = registered_color_targets(
        &sandbox,
        ["every-slot-first", "every-slot-again", "every-slot-second"],
    );
    for (helper, kernel_id, surface_id) in [
        (&first_helper, &first_kernel, "every-slot-first"),
        (&first_helper, &first_kernel, "every-slot-again"),
        (&second_helper, &second_kernel, "every-slot-second"),
    ] {
        let warm_up = drawing_the_batch(
            &sandbox,
            helper,
            vec![shaded_draw(kernel_id, 0, surface_id, 0)],
        );
        assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");
    }

    the_second_batch_while_the_first_is_held_back(
        &sandbox,
        || {
            drawing_the_batch(
                &sandbox,
                &first_helper,
                vec![
                    shaded_draw(&first_kernel, 0, "every-slot-first", 30),
                    shaded_draw(&first_kernel, 1, "every-slot-again", 100),
                ],
            )
        },
        || {
            drawing_the_batch(
                &sandbox,
                &second_helper,
                vec![shaded_draw(&second_kernel, 0, "every-slot-second", 180)],
            )
        },
        TheSecondBatch::WaitsForTheFirst,
    );
    for (target, red) in targets.iter().zip([30, 100, 180]) {
        assert!(
            red_of_every_pixel(&sandbox, target)
                .iter()
                .all(|&drawn| drawn == red),
            "a target does not hold the shade its own helper drew"
        );
    }
}
