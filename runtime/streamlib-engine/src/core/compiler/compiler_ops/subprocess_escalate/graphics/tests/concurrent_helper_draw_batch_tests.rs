// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Two helpers' batches of graphics draws at once: the second reaches the queue
//! while the first's work is held back on the GPU behind a host timeline the
//! test lets go, unless both draw one kernel through one descriptor set.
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
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// Longest a batch the test expects at the queue may take to reach it.
const A_BATCH_REACHES_THE_QUEUE_WITHIN: Duration = Duration::from_secs(30);

/// How long a batch that must wait stays away from the queue before the test
/// lets the held work go.
const A_WAITING_BATCH_IS_WATCHED_FOR: Duration = Duration::from_millis(500);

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

/// One `SIDE`² draw of `kernel_id` through descriptor set `frame_index` into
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
fn wait_for_the_batch_count_to_reach(
    sandbox: &GpuContextLimitedAccess,
    batch_count: usize,
    why_it_should_have: &str,
) {
    let gave_up_at = Instant::now() + A_BATCH_REACHES_THE_QUEUE_WITHIN;
    while sandbox.host_inner().graphics_batches_submitted() < batch_count {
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
/// must do as `the_second_batch` says; one that waits is watched for
/// [`A_WAITING_BATCH_IS_WATCHED_FOR`] before the first's work is let go.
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
            let watched_since = Instant::now();
            while watched_since.elapsed() < A_WAITING_BATCH_IS_WATCHED_FOR {
                assert_eq!(
                    sandbox.host_inner().graphics_batches_submitted(),
                    batches_before + 1,
                    "the second helper's batch reached the queue drawing through the descriptor \
                     set the first's held work still uses"
                );
                std::thread::yield_now();
            }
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

/// Two helpers drawing one cached kernel through two of its descriptor sets:
/// the second's batch is submitted while the first's is held back on the GPU.
#[test]
fn two_helpers_drawing_one_kernel_through_two_sets_are_in_flight_at_once() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("one kernel through two sets in flight: no GPU — skipping");
        return;
    };
    let (first_helper, second_helper) =
        (EscalateHandleRegistry::new(), EscalateHandleRegistry::new());
    let registering_the_kernel = |helper: &EscalateHandleRegistry| {
        register_graphics_kernel_or_panic(
            &sandbox,
            helper,
            register_from_slang("one-kernel-two-sets", &solid_red_fragment_slang(90)),
        )
        .handle_id
    };
    let (first_kernel, second_kernel) = (
        registering_the_kernel(&first_helper),
        registering_the_kernel(&second_helper),
    );
    let targets = registered_color_targets(&sandbox, ["two-sets-first", "two-sets-second"]);
    for (helper, kernel_id, frame_index, surface_id) in [
        (&first_helper, &first_kernel, 0, "two-sets-first"),
        (&second_helper, &second_kernel, 1, "two-sets-second"),
    ] {
        let warm_up = drawing_into(&sandbox, helper, kernel_id, frame_index, surface_id);
        assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");
    }

    the_second_batch_while_the_first_is_held_back(
        &sandbox,
        || drawing_into(&sandbox, &first_helper, &first_kernel, 0, "two-sets-first"),
        || {
            drawing_into(
                &sandbox,
                &second_helper,
                &second_kernel,
                1,
                "two-sets-second",
            )
        },
        TheSecondBatch::ReachesTheQueueMeanwhile,
    );
    for target in &targets {
        assert!(
            red_of_every_pixel(&sandbox, target)
                .iter()
                .all(|&drawn| drawn == 90),
            "a target does not hold the red its helper drew"
        );
    }
}

/// Two helpers drawing one cached kernel through one descriptor set: the
/// second's batch stays away from the queue while the first's work, which
/// reads the bindings staged on that set, is held back on the GPU, and each
/// target still holds what its own batch drew. A second batch restaging the set
/// would give the first's draw its bindings.
#[test]
fn a_second_helpers_batch_through_a_descriptor_set_in_use_waits_for_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("one descriptor set in use: no GPU — skipping");
        return;
    };
    let (first_helper, second_helper) =
        (EscalateHandleRegistry::new(), EscalateHandleRegistry::new());
    let registering_the_kernel = |helper: &EscalateHandleRegistry| {
        register_graphics_kernel_or_panic(
            &sandbox,
            helper,
            register_from_slang("one-set-in-use", &solid_red_fragment_slang(150)),
        )
        .handle_id
    };
    let (first_kernel, second_kernel) = (
        registering_the_kernel(&first_helper),
        registering_the_kernel(&second_helper),
    );
    let targets = registered_color_targets(&sandbox, ["one-set-first", "one-set-second"]);
    for (helper, kernel_id, surface_id) in [
        (&first_helper, &first_kernel, "one-set-first"),
        (&second_helper, &second_kernel, "one-set-second"),
    ] {
        let warm_up = drawing_into(&sandbox, helper, kernel_id, 0, surface_id);
        assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");
    }

    the_second_batch_while_the_first_is_held_back(
        &sandbox,
        || drawing_into(&sandbox, &first_helper, &first_kernel, 0, "one-set-first"),
        || {
            drawing_into(
                &sandbox,
                &second_helper,
                &second_kernel,
                0,
                "one-set-second",
            )
        },
        TheSecondBatch::WaitsForTheFirst,
    );
    for target in &targets {
        assert!(
            red_of_every_pixel(&sandbox, target)
                .iter()
                .all(|&drawn| drawn == 150),
            "a target does not hold the red its helper drew"
        );
    }
}
