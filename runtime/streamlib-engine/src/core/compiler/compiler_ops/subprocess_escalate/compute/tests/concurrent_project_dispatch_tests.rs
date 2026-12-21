// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Dispatches from two projects at once: submitted while the other's is still
//! running, each writing its own target.
//!
//! The dispatch a project must not wait for is held back on the GPU behind a
//! host timeline the test lets go, so a dispatch slow to reach the queue on a
//! loaded machine reads as the slow dispatch it is, and never as one that
//! waited for another's work.

use super::*;

/// A kernel that writes exactly 128/255, which every driver stores as 128: 0.5
/// falls halfway between 127 and 128, and Vulkan lets a driver round it either
/// way.
const WRITE_AT_ONCE_SLANG: &str = "\
[[vk::binding(0, 0)]] [format(\"rgba8\")] RWTexture2D<float4> written_image;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    float shade = 128.0 / 255.0;
    written_image[invocation.xy] = float4(shade, shade, shade, 1.0);
}
";

/// A kernel that writes the shade its push constant names, so each project's
/// dispatch of the one kernel leaves its own mark.
#[cfg(target_os = "linux")]
pub(super) const WRITE_A_PUSHED_SHADE_SLANG: &str = "\
struct Shade { uint shade; };
[[vk::push_constant]] ConstantBuffer<Shade> pushed;
[[vk::binding(0, 0)]] [format(\"rgba8\")] RWTexture2D<float4> shaded_image;
[numthreads(1, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    float shade = float(pushed.shade) / 255.0;
    shaded_image[invocation.xy] = float4(shade, shade, shade, 1.0);
}
";

/// Longest a dispatch the test expects at the queue may take to reach it.
#[cfg(target_os = "linux")]
const A_DISPATCH_REACHES_THE_QUEUE_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(target_os = "linux")]
fn register_the_shaded_kernel(sandbox: &GpuContextLimitedAccess) -> String {
    match handle_register_compute_kernel(
        sandbox,
        &EscalateHandleRegistry::default(),
        "reg-shaded".to_string(),
        EscalateRequestRegisterComputeKernel {
            push_constant_size: 4,
            ..register_from_slang(WRITE_A_PUSHED_SHADE_SLANG, "compute")
        },
    ) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("registering the shaded kernel failed: {other:?}"),
    }
}

/// One invocation of the shaded kernel, writing `shade` at pixel 0 of
/// `texture_id`.
#[cfg(target_os = "linux")]
fn shaded_dispatch(kernel_id: &str, texture_id: &str, shade: u8) -> OneDispatchUnderTest {
    OneDispatchUnderTest {
        push_constants_hex: u32::from(shade)
            .to_le_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        ..single_storage_image_dispatch(kernel_id, "shaded_image", texture_id, 1)
    }
}

#[cfg(target_os = "linux")]
pub(super) fn assert_each_holds_its_own_shade(
    sandbox: &GpuContextLimitedAccess,
    shade_of_each: &[(&str, u8)],
    held: &[crate::core::context::PooledTextureHandle],
) {
    for ((texture_id, shade), texture) in shade_of_each.iter().zip(held) {
        let pixels = read_back_rgba8(sandbox, texture_id, texture.texture(), texture_id);
        assert_eq!(
            pixels[..4],
            [*shade, *shade, *shade, 255],
            "{texture_id} holds another project's shade"
        );
    }
}

pub(super) fn single_storage_image_dispatch(
    kernel_id: &str,
    binding_name: &str,
    texture_id: &str,
    group_count: u32,
) -> OneDispatchUnderTest {
    OneDispatchUnderTest {
        bindings: vec![DispatchBindingUnderTest {
            kind: EscalateComputeBindingKind::StorageImage,
            name: binding_name.to_string(),
            target_id: texture_id.to_string(),
        }],
        group_count_x: group_count,
        group_count_y: group_count,
        group_count_z: 1,
        kernel_id: kernel_id.to_string(),
        push_constants_hex: String::new(),
        request_id: format!("{kernel_id}-dispatch"),
    }
}

/// Every later compute dispatch of `sandbox` held back on the GPU until the
/// returned timeline reaches 1, and the device it is held on.
#[cfg(target_os = "linux")]
pub(super) fn hold_every_compute_dispatch_back(
    sandbox: &GpuContextLimitedAccess,
) -> (
    std::sync::Arc<crate::vulkan::rhi::HostVulkanDevice>,
    std::sync::Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
) {
    let host = sandbox.host_inner();
    let device = std::sync::Arc::clone(&host.device().inner);
    let gate = std::sync::Arc::new(
        crate::vulkan::rhi::HostVulkanTimelineSemaphore::new(device.device(), 0)
            .expect("a host timeline"),
    );
    host.hold_every_compute_batch_back_until(std::sync::Arc::clone(&gate), 1);
    (device, gate)
}

/// Wait until `sandbox` has submitted `submission_count` batches of compute
/// dispatches, failing with `why_it_should_have` after
/// [`A_DISPATCH_REACHES_THE_QUEUE_WITHIN`]. Counted on the context, not the
/// device, which every test in a process shares.
#[cfg(target_os = "linux")]
pub(super) fn wait_for_the_submission_count_to_reach(
    sandbox: &GpuContextLimitedAccess,
    submission_count: usize,
    why_it_should_have: &str,
) {
    let gave_up_at = std::time::Instant::now() + A_DISPATCH_REACHES_THE_QUEUE_WITHIN;
    while sandbox.host_inner().compute_batches_submitted() < submission_count {
        assert!(
            std::time::Instant::now() < gave_up_at,
            "{why_it_should_have}"
        );
        std::thread::yield_now();
    }
}

/// Two helpers' dispatches of two kernels, as two projects make them: the
/// second is submitted while the first's work is held back on the GPU. A
/// dispatch holding one shared lock through its wait would keep the second
/// from the queue until the first's work ran.
///
/// The second project dispatches once before the first starts, as a project
/// does every frame after its first: lavapipe creates an image view under
/// the lock its queue holds while work runs, so a first-ever bind of a
/// texture waits for the queue there.
#[cfg(target_os = "linux")]
#[test]
fn a_second_projects_dispatch_is_submitted_while_the_firsts_is_still_running() {
    use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("overlapping dispatches: no GPU — skipping");
        return;
    };
    let first_kernel_id = register_the_shaded_kernel(&sandbox);
    let write_kernel_id = register_slang_kernel(&sandbox, WRITE_AT_ONCE_SLANG);
    let held = seeded_chain_textures(&sandbox, ["overlap-first", "overlap-written"]);
    let second_projects_dispatch =
        || single_storage_image_dispatch(&write_kernel_id, "written_image", "overlap-written", 8);
    let warm_up = run_one_dispatch(
        &sandbox,
        "second-project-warm-up".to_string(),
        second_projects_dispatch(),
    );
    assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");

    let (device, gate) = hold_every_compute_dispatch_back(&sandbox);
    let submissions_before = sandbox.host_inner().compute_batches_submitted();
    std::thread::scope(|scope| {
        // Dropped before the scope joins the projects' threads, a panic included.
        let gpu = GpuLetGoOnDrop::holding_back(&device, &gate);
        let first_project = scope.spawn(|| {
            run_one_dispatch(
                &sandbox,
                "first-project".to_string(),
                shaded_dispatch(&first_kernel_id, "overlap-first", 200),
            )
        });
        wait_for_the_submission_count_to_reach(
            &sandbox,
            submissions_before + 1,
            "the first project's dispatch never reached the queue",
        );
        let second_project = scope.spawn(|| {
            run_one_dispatch(
                &sandbox,
                "second-project".to_string(),
                second_projects_dispatch(),
            )
        });
        wait_for_the_submission_count_to_reach(
            &sandbox,
            submissions_before + 2,
            "the second project's dispatch never reached the queue while the first's work was \
             held back: the two serialized on a wait",
        );

        gpu.let_go();
        for (project, response) in [
            ("second", second_project.join()),
            ("first", first_project.join()),
        ] {
            let response = response.expect("a project's thread");
            assert!(
                matches!(response, EscalateResponse::Ok(_)),
                "the {project} project's dispatch: {response:?}"
            );
        }
    });
    drop(held);
}

/// Two projects dispatching one cached kernel over and over each write their
/// own target.
#[test]
fn two_projects_dispatching_one_kernel_each_write_their_own_target() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("one kernel, two projects: no GPU — skipping");
        return;
    };
    let write_kernel_id = register_slang_kernel(&sandbox, WRITE_AT_ONCE_SLANG);
    let held = seeded_chain_textures(&sandbox, ["shared-kernel-a", "shared-kernel-b"]);
    std::thread::scope(|scope| {
        let projects: Vec<_> = ["shared-kernel-a", "shared-kernel-b"]
            .into_iter()
            .map(|texture_id| {
                let sandbox = &sandbox;
                let write_kernel_id = &write_kernel_id;
                scope.spawn(move || {
                    (0..16)
                        .map(|_| {
                            run_one_dispatch(
                                sandbox,
                                texture_id.to_string(),
                                single_storage_image_dispatch(
                                    write_kernel_id,
                                    "written_image",
                                    texture_id,
                                    8,
                                ),
                            )
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for project in projects {
            for response in project.join().expect("a project's thread") {
                assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
            }
        }
    });
    for (texture_id, texture) in ["shared-kernel-a", "shared-kernel-b"]
        .into_iter()
        .zip(&held)
    {
        let pixels = read_back_rgba8(&sandbox, texture_id, texture.texture(), texture_id);
        assert_every_pixel_is(&pixels, [128, 128, 128, 255], texture_id);
    }
    drop(held);
}

/// Two projects dispatching one kernel: the second is submitted while the
/// first's work is held back on the GPU, and each writes its own shade. A
/// kernel with one descriptor set would hold the second until the first's work
/// ran.
#[cfg(target_os = "linux")]
#[test]
fn a_second_projects_dispatch_of_the_same_kernel_is_submitted_while_the_firsts_is_still_running() {
    use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("overlapping dispatches of one kernel: no GPU — skipping");
        return;
    };
    let kernel_id = register_the_shaded_kernel(&sandbox);
    let held = seeded_chain_textures(&sandbox, ["one-kernel-first", "one-kernel-second"]);
    let shaded_dispatch =
        |texture_id: &str, shade: u8| shaded_dispatch(&kernel_id, texture_id, shade);
    // The second project's texture is bound once first; see the warm-up in
    // `a_second_projects_dispatch_is_submitted_while_the_firsts_is_still_running`.
    let warm_up = run_one_dispatch(
        &sandbox,
        "one-kernel-warm-up".to_string(),
        shaded_dispatch("one-kernel-second", 0),
    );
    assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");

    let (device, gate) = hold_every_compute_dispatch_back(&sandbox);
    let submissions_before = sandbox.host_inner().compute_batches_submitted();
    std::thread::scope(|scope| {
        // Dropped before the scope joins the projects' threads, a panic included.
        let gpu = GpuLetGoOnDrop::holding_back(&device, &gate);
        let first_project = scope.spawn(|| {
            run_one_dispatch(
                &sandbox,
                "one-kernel-first".to_string(),
                shaded_dispatch("one-kernel-first", 200),
            )
        });
        wait_for_the_submission_count_to_reach(
            &sandbox,
            submissions_before + 1,
            "the first project's dispatch never reached the queue",
        );
        let second_project = scope.spawn(|| {
            run_one_dispatch(
                &sandbox,
                "one-kernel-second".to_string(),
                shaded_dispatch("one-kernel-second", 64),
            )
        });
        wait_for_the_submission_count_to_reach(
            &sandbox,
            submissions_before + 2,
            "the second project's dispatch of the same kernel never reached the queue while the \
             first's work was held back: they serialized on the kernel",
        );

        gpu.let_go();
        for (project, response) in [
            ("second", second_project.join()),
            ("first", first_project.join()),
        ] {
            let response = response.expect("a project's thread");
            assert!(
                matches!(response, EscalateResponse::Ok(_)),
                "the {project} project's dispatch: {response:?}"
            );
        }
    });
    assert_each_holds_its_own_shade(
        &sandbox,
        &[("one-kernel-first", 200), ("one-kernel-second", 64)],
        &held,
    );
    drop(held);
}

/// Three projects dispatching one kernel, which holds two batch descriptor
/// sets: with the first two's work held back on the GPU, the third waits for a
/// set to come free and stays away from the queue until their work runs, and
/// each project still writes its own shade. A third dispatch taking a set still
/// in use would rewrite a running dispatch's bindings.
#[cfg(target_os = "linux")]
#[test]
fn a_third_projects_dispatch_of_a_kernel_with_both_sets_in_flight_waits_for_one() {
    use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a kernel with every batch set in flight: no GPU — skipping");
        return;
    };
    assert_eq!(crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS, 2);
    let kernel_id = register_the_shaded_kernel(&sandbox);
    let projects = [
        ("busy-first", 200),
        ("busy-second", 120),
        ("busy-third", 40),
    ];
    let held = seeded_chain_textures(&sandbox, projects.map(|(texture_id, _)| texture_id));
    // Every project's texture is bound once first; see the warm-up in
    // `a_second_projects_dispatch_is_submitted_while_the_firsts_is_still_running`.
    for (texture_id, _) in projects {
        let warm_up = run_one_dispatch(
            &sandbox,
            format!("{texture_id}-warm-up"),
            shaded_dispatch(&kernel_id, texture_id, 0),
        );
        assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");
    }

    let (device, gate) = hold_every_compute_dispatch_back(&sandbox);
    let submissions_before = sandbox.host_inner().compute_batches_submitted();
    let waits_for_a_free_set_before = sandbox.host_inner().batches_waiting_for_a_free_slot();
    std::thread::scope(|scope| {
        // Dropped before the scope joins the projects' threads, a panic included.
        let gpu = GpuLetGoOnDrop::holding_back(&device, &gate);
        let mut running_projects = Vec::new();
        for (index, (texture_id, shade)) in projects.into_iter().enumerate() {
            let sandbox = &sandbox;
            let kernel_id = &kernel_id;
            running_projects.push(scope.spawn(move || {
                run_one_dispatch(
                    sandbox,
                    texture_id.to_string(),
                    shaded_dispatch(kernel_id, texture_id, shade),
                )
            }));
            if index < 2 {
                wait_for_the_submission_count_to_reach(
                    sandbox,
                    submissions_before + index + 1,
                    "a project with a batch descriptor set free never reached the queue",
                );
            }
        }
        // The third dispatch found both of the kernel's sets in use and went
        // to wait, rather than being slow to reach the sets at all.
        let gave_up_at = std::time::Instant::now() + A_DISPATCH_REACHES_THE_QUEUE_WITHIN;
        while sandbox.host_inner().batches_waiting_for_a_free_slot() == waits_for_a_free_set_before
        {
            assert!(
                std::time::Instant::now() < gave_up_at,
                "the third project's dispatch never found both of the kernel's batch descriptor \
                 sets in use"
            );
            std::thread::yield_now();
        }
        assert_eq!(
            sandbox.host_inner().compute_batches_submitted(),
            submissions_before + 2,
            "the third project's dispatch reached the queue while both of the kernel's batch \
             descriptor sets were still in use"
        );

        gpu.let_go();
        wait_for_the_submission_count_to_reach(
            &sandbox,
            submissions_before + 3,
            "the third project's dispatch never reached the queue once the first two's work ran",
        );
        for project in running_projects {
            let response = project.join().expect("a project's thread");
            assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
        }
    });
    assert_each_holds_its_own_shade(&sandbox, &projects, &held);
    drop(held);
}

/// Three projects dispatching one kernel, which holds two batch descriptor
/// sets, the first two's work held back on the GPU behind two gates: the third
/// waits on the set whose work completes first, so once only the first's work
/// is let go it reaches the queue, the second's still held. Waiting on the set
/// the second holds would keep it from the queue until that work ran too.
#[cfg(target_os = "linux")]
#[test]
fn a_third_projects_dispatch_with_both_sets_in_flight_takes_the_first_to_come_free() {
    use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
    use crate::vulkan::rhi::gpu_let_go_on_drop_test_fixture::{
        GpuLetGoOfEveryOneOnDrop, GpuLetGoOnDrop,
    };

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a kernel with every batch set in flight: no GPU — skipping");
        return;
    };
    assert_eq!(crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS, 2);
    let kernel_id = register_the_shaded_kernel(&sandbox);
    let projects = [
        ("first-to-free", 200),
        ("held-longer", 120),
        ("waiting-third", 40),
    ];
    let held = seeded_chain_textures(&sandbox, projects.map(|(texture_id, _)| texture_id));
    // Every project's texture is bound once first; see the warm-up in
    // `a_second_projects_dispatch_is_submitted_while_the_firsts_is_still_running`.
    for (texture_id, _) in projects {
        let warm_up = run_one_dispatch(
            &sandbox,
            format!("{texture_id}-warm-up"),
            shaded_dispatch(&kernel_id, texture_id, 0),
        );
        assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");
    }

    let (device, first_gate) = hold_every_compute_dispatch_back(&sandbox);
    let second_gate = std::sync::Arc::new(
        HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline"),
    );
    let third_gate = std::sync::Arc::new(
        HostVulkanTimelineSemaphore::new(device.device(), 1).expect("a host timeline"),
    );
    let gates = [&first_gate, &second_gate, &third_gate];
    let submissions_before = sandbox.host_inner().compute_batches_submitted();
    let waits_for_a_free_set_before = sandbox.host_inner().batches_waiting_for_a_free_slot();
    std::thread::scope(|scope| {
        // Dropped before the scope joins the projects' threads, a panic included.
        let second_held = GpuLetGoOnDrop::holding_back(&device, &second_gate);
        let first_held = GpuLetGoOnDrop::holding_back(&device, &first_gate);
        // Dropped before either drains the device, so neither drain waits on
        // work only the other lets go.
        let every_one_held = [&first_held, &second_held];
        let _both_let_go_before_either_drains = GpuLetGoOfEveryOneOnDrop(&every_one_held);
        let mut running_projects = Vec::new();
        for (index, (texture_id, shade)) in projects.into_iter().enumerate() {
            sandbox
                .host_inner()
                .hold_every_compute_batch_back_until(std::sync::Arc::clone(gates[index]), 1);
            let sandbox = &sandbox;
            let kernel_id = &kernel_id;
            running_projects.push(scope.spawn(move || {
                run_one_dispatch(
                    sandbox,
                    texture_id.to_string(),
                    shaded_dispatch(kernel_id, texture_id, shade),
                )
            }));
            if index < 2 {
                wait_for_the_submission_count_to_reach(
                    sandbox,
                    submissions_before + index + 1,
                    "a project with a batch descriptor set free never reached the queue",
                );
            }
        }
        let gave_up_at = std::time::Instant::now() + A_DISPATCH_REACHES_THE_QUEUE_WITHIN;
        while sandbox.host_inner().batches_waiting_for_a_free_slot() == waits_for_a_free_set_before
        {
            assert!(
                std::time::Instant::now() < gave_up_at,
                "the third project's dispatch never found both of the kernel's batch descriptor \
                 sets in use"
            );
            std::thread::yield_now();
        }

        first_held.let_go();
        wait_for_the_submission_count_to_reach(
            &sandbox,
            submissions_before + 3,
            "the third project's dispatch waited on the set whose work is still held, not the \
             one whose work was let go",
        );
        second_held.let_go();
        for project in running_projects {
            let response = project.join().expect("a project's thread");
            assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
        }
    });
    assert_each_holds_its_own_shade(&sandbox, &projects, &held);
    drop(held);
}

/// Compute dispatches pick their kernel's descriptor-set slots under the one
/// lock every batch of passes submits under, raster and compute alike: a
/// dispatch waits while another holder keeps that lock, then runs once it
/// lets go.
///
/// Mental-revert: compute batches taking their slots under a lock of their
/// own run the dispatch while the shared lock is held.
#[test]
fn a_dispatch_waits_while_another_holder_keeps_the_lock_every_pass_list_submits_under() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a dispatch waits on the shared lock: no GPU — skipping");
        return;
    };
    let brighten = register_slang_kernel(&sandbox, BRIGHTEN_SLANG);
    let held_textures = seeded_chain_textures(&sandbox, ["held-lock-seed", "held-lock-written"]);

    let held_lock = sandbox
        .host_inner()
        .hold_the_lock_every_pass_list_submits_under();
    super::super::super::assert_a_per_frame_op_waits_for_its_held_kernel_then_succeeds(
        "dispatch",
        held_lock,
        || {
            run_a_dispatch_batch(
                &sandbox,
                "held-lock".to_string(),
                DispatchBatchUnderTest {
                    dispatches: vec![batched_dispatch(
                        &brighten,
                        ("unbrightened_image", "held-lock-seed"),
                        ("brightened_image", "held-lock-written"),
                    )],
                    request_id: "held-lock".to_string(),
                },
            )
        },
    );
    drop(held_textures);
}
