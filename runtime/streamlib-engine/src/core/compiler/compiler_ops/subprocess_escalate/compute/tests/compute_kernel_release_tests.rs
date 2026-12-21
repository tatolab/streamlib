// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A compute kernel a helper registered, released through `release_handle` or
//! with the helper's teardown: the cache lets it go with its last registration,
//! and its pipeline goes with it.

use std::sync::{Arc, Weak};

use super::super::super::handle_escalate_op;
use super::super::super::handle_lifecycle::release_everything_a_torn_down_helper_held;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateRequest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestReleaseHandle;

/// A kernel whose workgroup width is `width`, as a kernel sized by an input is:
/// each width is a different shader, so a different kernel id.
fn fill_kernel_of_workgroup_width(width: u32) -> String {
    format!(
        "\
[[vk::binding(0, 0)]] [format(\"rgba8\")] RWTexture2D<float4> filled_image;
[numthreads({width}, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    filled_image[invocation.xy] = float4(1.0, 0.0, 0.0, 1.0);
}}
"
    )
}

fn register_through_the_escalate_op(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    source: &str,
) -> String {
    let response = handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::RegisterComputeKernel(register_from_slang(source, "compute")),
    )
    .expect("a register op is answered");
    match response {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("registering the kernel failed: {other:?}"),
    }
}

fn release_through_the_escalate_op(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    kernel_id: &str,
) -> EscalateResponse {
    handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
            request_id: "release-kernel".to_string(),
            handle_id: kernel_id.to_string(),
        }),
    )
    .expect("a release op is answered")
}

/// The kernel cached under `kernel_id`, held weakly so holding it keeps nothing
/// alive; `None` once no registration holds it.
fn the_cached_kernel_held_weakly(
    sandbox: &GpuContextLimitedAccess,
    kernel_id: &str,
) -> Option<Weak<crate::vulkan::rhi::VulkanComputeKernel>> {
    sandbox
        .escalate(|full| {
            Ok(full
                .compute_kernel_by_id(kernel_id)
                .map(|kernel| Arc::downgrade(&kernel)))
        })
        .expect("looking a kernel up never fails")
}

#[test]
fn a_registered_compute_kernel_is_released_through_release_handle() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_registered_compute_kernel_is_released: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::default();
    let kernel_id =
        register_through_the_escalate_op(&sandbox, &registry, &fill_kernel_of_workgroup_width(8));
    let kernel =
        the_cached_kernel_held_weakly(&sandbox, &kernel_id).expect("a registered kernel is cached");

    let released = release_through_the_escalate_op(&sandbox, &registry, &kernel_id);
    assert!(
        matches!(released, EscalateResponse::Ok(_)),
        "releasing a registered kernel must succeed: {released:?}"
    );
    assert!(
        the_cached_kernel_held_weakly(&sandbox, &kernel_id).is_none(),
        "the cache still holds a kernel no registration holds"
    );
    assert!(
        kernel.upgrade().is_none(),
        "the released kernel, and its pipeline with it, outlived its last registration"
    );

    let message = refusal_message(release_through_the_escalate_op(
        &sandbox, &registry, &kernel_id,
    ));
    assert!(message.contains("not found in registry"), "{message}");
}

/// One id names every registration of one shader, so a kernel two nodes built
/// from the same source lives until both let it go.
#[test]
fn a_kernel_registered_twice_lives_until_both_registrations_are_released() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_kernel_registered_twice: no GPU — skipping");
        return;
    };
    let first_helper = EscalateHandleRegistry::default();
    let second_helper = EscalateHandleRegistry::default();
    let source = fill_kernel_of_workgroup_width(16);
    let kernel_id = register_through_the_escalate_op(&sandbox, &first_helper, &source);
    assert_eq!(
        register_through_the_escalate_op(&sandbox, &second_helper, &source),
        kernel_id,
        "one shader is one kernel id"
    );

    let released = release_through_the_escalate_op(&sandbox, &first_helper, &kernel_id);
    assert!(matches!(released, EscalateResponse::Ok(_)), "{released:?}");
    let kernel = the_cached_kernel_held_weakly(&sandbox, &kernel_id)
        .expect("the second helper's registration still holds the kernel");

    let message = refusal_message(release_through_the_escalate_op(
        &sandbox,
        &first_helper,
        &kernel_id,
    ));
    assert!(
        message.contains("not found in registry"),
        "a helper released a registration only another helper held: {message}"
    );

    let released = release_through_the_escalate_op(&sandbox, &second_helper, &kernel_id);
    assert!(matches!(released, EscalateResponse::Ok(_)), "{released:?}");
    assert!(
        kernel.upgrade().is_none(),
        "the kernel outlived both registrations"
    );
}

/// A kernel rebuilt for each of a hundred sizes, each replaced one released as
/// a computed value's close releases it: only the newest is left, and every
/// replaced pipeline is gone.
#[test]
fn a_hundred_replaced_kernels_leave_only_the_newest_alive() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_hundred_replaced_kernels: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::default();
    let mut replaced_kernels = Vec::new();
    let mut held_kernel_id: Option<String> = None;
    for width in 1..=100 {
        let kernel_id = register_through_the_escalate_op(
            &sandbox,
            &registry,
            &fill_kernel_of_workgroup_width(width),
        );
        if let Some(replaced_kernel_id) = held_kernel_id.replace(kernel_id) {
            replaced_kernels.push(
                the_cached_kernel_held_weakly(&sandbox, &replaced_kernel_id)
                    .expect("the replaced kernel is cached until it is released"),
            );
            let released =
                release_through_the_escalate_op(&sandbox, &registry, &replaced_kernel_id);
            assert!(matches!(released, EscalateResponse::Ok(_)), "{released:?}");
        }
    }

    let still_alive = replaced_kernels
        .iter()
        .filter(|kernel| kernel.upgrade().is_some())
        .count();
    assert_eq!(still_alive, 0, "replaced kernels outlived their release");
    assert!(
        the_cached_kernel_held_weakly(&sandbox, &held_kernel_id.expect("a kernel was built"))
            .is_some(),
        "the newest kernel, still held, was released"
    );
}

/// A helper that crashes never sends `release_handle`, so every registration it
/// held goes with its bridge, while another helper's registration of the same
/// kernel keeps it.
#[test]
fn a_torn_down_helpers_kernel_registrations_are_released_and_another_helpers_kept() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_torn_down_helpers_kernel_registrations: no GPU — skipping");
        return;
    };
    let crashed_helper = EscalateHandleRegistry::default();
    let other_helper = EscalateHandleRegistry::default();
    let shared_source = fill_kernel_of_workgroup_width(32);
    let only_the_crashed_helpers = register_through_the_escalate_op(
        &sandbox,
        &crashed_helper,
        &fill_kernel_of_workgroup_width(64),
    );
    // Registered twice, as two kernel objects of one node hold it.
    let shared = register_through_the_escalate_op(&sandbox, &crashed_helper, &shared_source);
    register_through_the_escalate_op(&sandbox, &crashed_helper, &shared_source);
    register_through_the_escalate_op(&sandbox, &other_helper, &shared_source);
    let crashed_helpers_kernel =
        the_cached_kernel_held_weakly(&sandbox, &only_the_crashed_helpers).expect("cached");

    release_everything_a_torn_down_helper_held(&sandbox, &crashed_helper);

    assert!(
        crashed_helpers_kernel.upgrade().is_none(),
        "the crashed helper's kernel outlived it"
    );
    let shared_kernel = the_cached_kernel_held_weakly(&sandbox, &shared)
        .expect("the other helper's registration still holds the shared kernel");
    let released = release_through_the_escalate_op(&sandbox, &other_helper, &shared);
    assert!(matches!(released, EscalateResponse::Ok(_)), "{released:?}");
    assert!(
        shared_kernel.upgrade().is_none(),
        "the crashed helper's two registrations were not both released"
    );
}

/// How long a release made while GPU work runs is given to answer before it is
/// taken to wait for that work.
#[cfg(target_os = "linux")]
const A_RELEASE_ANSWERS_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

/// How long the GPU work a test let go of is given to complete.
#[cfg(target_os = "linux")]
const LET_GO_WORK_COMPLETES_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// Let go of every hold of `sandbox`'s context once the GPU work its holds name
/// has completed, waiting for none of the work another test in this process
/// submits on the shared device.
#[cfg(target_os = "linux")]
fn let_go_of_the_holds_once_the_gpu_work_so_far_completes(sandbox: &GpuContextLimitedAccess) {
    let still_held = sandbox
        .host_inner()
        .let_go_of_the_pass_list_holds_once_their_submissions_complete(
            LET_GO_WORK_COMPLETES_WITHIN,
        );
    assert_eq!(still_held, 0, "the GPU work let go of did not complete");
}

/// A helper releasing a kernel while its own last batch dispatching that
/// kernel is still held back on the GPU is answered at once, and the kernel is
/// not freed under the batch: it lives until the batch has run, and goes then.
#[cfg(target_os = "linux")]
#[test]
fn a_kernel_a_helper_releases_while_its_own_batch_runs_is_freed_only_once_the_batch_ran() {
    use super::concurrent_project_dispatch_tests::{
        hold_every_compute_dispatch_back, single_storage_image_dispatch,
        wait_for_the_submission_count_to_reach,
    };
    use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a kernel released while its batch runs: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::default();
    let kernel_id =
        register_through_the_escalate_op(&sandbox, &registry, &fill_kernel_of_workgroup_width(5));
    let held = seeded_chain_textures(&sandbox, ["released-while-dispatched"]);
    let dispatch = || {
        single_storage_image_dispatch(&kernel_id, "filled_image", "released-while-dispatched", 1)
    };
    // Bound once first; see the warm-up in `concurrent_project_dispatch_tests`.
    let warm_up = run_one_dispatch(&sandbox, "warm-up".to_string(), dispatch());
    assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");
    let kernel =
        the_cached_kernel_held_weakly(&sandbox, &kernel_id).expect("a registered kernel is cached");

    let (device, gate) = hold_every_compute_dispatch_back(&sandbox);
    let submissions_before = sandbox.host_inner().compute_batches_submitted();
    let (released, answered_while_the_batch_was_held, alive_while_the_batch_was_held) =
        std::thread::scope(|scope| {
            // Dropped before the scope joins the threads, a panic included.
            let gpu = GpuLetGoOnDrop::holding_back(&device, &gate);
            let dispatching =
                scope.spawn(|| run_one_dispatch(&sandbox, "held".to_string(), dispatch()));
            wait_for_the_submission_count_to_reach(
                &sandbox,
                submissions_before + 1,
                "the helper's batch never reached the queue",
            );
            let releasing =
                scope.spawn(|| release_through_the_escalate_op(&sandbox, &registry, &kernel_id));
            let releasing_since = std::time::Instant::now();
            while !releasing.is_finished() && releasing_since.elapsed() < A_RELEASE_ANSWERS_WITHIN {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let answered_while_the_batch_was_held = releasing.is_finished();
            let alive_while_the_batch_was_held = kernel.upgrade().is_some();
            gpu.let_go();
            let dispatched = dispatching.join().expect("the dispatch's thread");
            assert!(
                matches!(dispatched, EscalateResponse::Ok(_)),
                "{dispatched:?}"
            );
            (
                releasing.join().expect("the release's thread"),
                answered_while_the_batch_was_held,
                alive_while_the_batch_was_held,
            )
        });
    let_go_of_the_holds_once_the_gpu_work_so_far_completes(&sandbox);

    assert!(matches!(released, EscalateResponse::Ok(_)), "{released:?}");
    assert!(
        answered_while_the_batch_was_held,
        "the helper's release waited for the GPU to run its batch"
    );
    assert!(
        alive_while_the_batch_was_held,
        "the kernel was freed while the helper's batch dispatching it was still held on the GPU"
    );
    assert!(
        the_cached_kernel_held_weakly(&sandbox, &kernel_id).is_none(),
        "the released registration is still cached"
    );
    assert!(
        kernel.upgrade().is_none(),
        "the kernel outlived the batch that used it, after its last registration went"
    );
    drop(held);
}

/// A kernel declaring nothing, which a recording dispatches with nothing bound.
#[cfg(target_os = "linux")]
const A_KERNEL_BINDING_NOTHING_SLANG: &str = "\
[numthreads(1, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
}
";

/// A torn-down helper's kernel, still used by GPU work no batch of its own
/// holds it for, is released without the teardown waiting for that work, kept
/// while it runs, and let go of once it has run.
#[cfg(target_os = "linux")]
#[test]
fn a_torn_down_helpers_kernel_still_in_use_is_kept_until_its_work_runs_then_let_go() {
    use crate::vulkan::rhi::a_release_while_gpu_work_is_held_back_test_fixture::release_while_its_own_work_is_held_back;
    use crate::vulkan::rhi::{HostVulkanTimelineSemaphore, RhiCommandRecorder};

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a torn-down helper's kernel still in use: no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let registry = EscalateHandleRegistry::default();
    let kernel_id =
        register_through_the_escalate_op(&sandbox, &registry, A_KERNEL_BINDING_NOTHING_SLANG);
    let gate = HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline");
    let mut recorder = RhiCommandRecorder::new(&host_device, "a recording of the helper's kernel")
        .expect("a recorder");
    let kernel = {
        let kernel = host
            .compute_kernel_by_id(&kernel_id)
            .expect("a registered kernel is cached");
        recorder.begin().expect("begin");
        recorder
            .record_staged_dispatch(kernel.begin_dispatch(), 0, 1, 1, 1)
            .expect("the dispatch records");
        recorder
            .host_inner_mut()
            .submit_waiting_and_signaling_timeline(Some((&gate, 1)), None)
            .expect("the recording is held back");
        // Not looked up through an escalate, whose device-idle wait would wait
        // for the held-back recording.
        Arc::downgrade(&kernel)
    };
    // Bounds what the teardown may wait for the GPU, for a teardown that waits.
    host.wait_on_a_batchs_submission_at_most(Some(std::time::Duration::from_millis(200)));

    // Torn down on a worker, the recording let go of whatever happens to it, so
    // a teardown that waits for the recording ends rather than hangs the test.
    let mut seen_while_its_work_was_held = None;
    let what_the_teardown_did =
        release_while_its_own_work_is_held_back(&host_device, &gate, || {
            release_everything_a_torn_down_helper_held(&sandbox, &registry);
            seen_while_its_work_was_held = Some((
                kernel.upgrade().is_some(),
                host.compute_kernel_by_id(&kernel_id).is_some(),
            ));
        });
    let (alive_while_its_work_was_held, registered_while_its_work_was_held) =
        seen_while_its_work_was_held.expect("the teardown ended");
    recorder
        .wait_for_completion()
        .expect("the recording completes once let go");
    let_go_of_the_holds_once_the_gpu_work_so_far_completes(&sandbox);
    host.wait_on_a_batchs_submission_at_most(None);

    what_the_teardown_did
        .assert_it_ended_while_the_work_was_held("a teardown of a helper whose kernel is in use");
    assert!(
        alive_while_its_work_was_held,
        "the kernel was freed while a recording of it was still held on the GPU"
    );
    assert!(
        !registered_while_its_work_was_held,
        "the torn-down helper's registration was kept rather than released"
    );
    assert!(
        kernel.upgrade().is_none(),
        "the torn-down helper's kernel was never let go of once the GPU work using it ran"
    );
}

/// A helper releasing a kernel while another stream's GPU work is held back is
/// answered without waiting for that work, and the other stream submits
/// meanwhile without stalling.
#[cfg(target_os = "linux")]
#[test]
fn a_kernel_a_helper_releases_while_another_streams_work_runs_waits_for_none_of_it() {
    use crate::vulkan::rhi::a_release_while_gpu_work_is_held_back_test_fixture::release_while_another_streams_work_is_held_back;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a kernel released while another stream runs: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::default();
    let kernel_id =
        register_through_the_escalate_op(&sandbox, &registry, &fill_kernel_of_workgroup_width(3));
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let mut released = None;
    release_while_another_streams_work_is_held_back(&host_device, || {
        released = Some(release_through_the_escalate_op(
            &sandbox, &registry, &kernel_id,
        ));
    })
    .assert_neither_waited_on_the_other("a helper's kernel");
    assert!(
        matches!(released, Some(EscalateResponse::Ok(_))),
        "{released:?}"
    );
}

/// The kernel `helper` dispatches `kernel_id` through, over a descriptor ring
/// of its own while it holds a registration of it, held weakly.
#[cfg(target_os = "linux")]
fn the_helpers_own_kernel_held_weakly(
    sandbox: &GpuContextLimitedAccess,
    helper: &EscalateHandleRegistry,
    kernel_id: &str,
) -> Weak<crate::vulkan::rhi::VulkanComputeKernel> {
    let kernel = helper
        .compute_kernel_the_helper_dispatches(sandbox.host_inner(), kernel_id)
        .expect("a helper dispatches the kernel it registered");
    Arc::downgrade(&kernel)
}

/// A helper holding two registrations of one kernel dispatches it through a
/// kernel of its own, apart from the one the cache holds, and keeps it past its
/// first release. Its last release, while its own batch dispatching that
/// kernel is held back on the GPU, is answered at once and does not free the
/// helper's own kernel under the batch: it goes once the batch has run.
#[cfg(target_os = "linux")]
#[test]
fn the_helpers_own_kernel_goes_at_its_last_release_once_the_batch_using_it_ran() {
    use super::concurrent_project_dispatch_tests::{
        hold_every_compute_dispatch_back, single_storage_image_dispatch,
        wait_for_the_submission_count_to_reach,
    };
    use super::dispatch_under_test::run_one_dispatch_of_the_helper;
    use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a helper's own kernel at its last release: no GPU — skipping");
        return;
    };
    let helper = EscalateHandleRegistry::default();
    let source = fill_kernel_of_workgroup_width(6);
    let kernel_id = register_through_the_escalate_op(&sandbox, &helper, &source);
    assert_eq!(
        register_through_the_escalate_op(&sandbox, &helper, &source),
        kernel_id,
        "one shader is one kernel id"
    );
    let own_kernel = the_helpers_own_kernel_held_weakly(&sandbox, &helper, &kernel_id);
    let cached_kernel =
        the_cached_kernel_held_weakly(&sandbox, &kernel_id).expect("a registered kernel is cached");
    assert!(
        !Weak::ptr_eq(&own_kernel, &cached_kernel),
        "the helper dispatches through the kernel the cache shares, not one of its own"
    );
    let held = seeded_chain_textures(&sandbox, ["own-kernel-released-while-dispatched"]);
    let dispatch = || {
        single_storage_image_dispatch(
            &kernel_id,
            "filled_image",
            "own-kernel-released-while-dispatched",
            1,
        )
    };
    // Bound once first; see the warm-up in `concurrent_project_dispatch_tests`.
    let warm_up =
        run_one_dispatch_of_the_helper(&sandbox, &helper, "warm-up".to_string(), dispatch());
    assert!(matches!(warm_up, EscalateResponse::Ok(_)), "{warm_up:?}");

    let first_release = release_through_the_escalate_op(&sandbox, &helper, &kernel_id);
    assert!(
        matches!(first_release, EscalateResponse::Ok(_)),
        "{first_release:?}"
    );
    assert!(
        Weak::ptr_eq(
            &the_helpers_own_kernel_held_weakly(&sandbox, &helper, &kernel_id),
            &own_kernel
        ),
        "the helper's own kernel was let go of while it still holds a registration"
    );

    let (device, gate) = hold_every_compute_dispatch_back(&sandbox);
    let submissions_before = sandbox.host_inner().compute_batches_submitted();
    let (last_release, answered_while_the_batch_was_held, alive_while_the_batch_was_held) =
        std::thread::scope(|scope| {
            // Dropped before the scope joins the threads, a panic included.
            let gpu = GpuLetGoOnDrop::holding_back(&device, &gate);
            let dispatching = scope.spawn(|| {
                run_one_dispatch_of_the_helper(&sandbox, &helper, "held".to_string(), dispatch())
            });
            wait_for_the_submission_count_to_reach(
                &sandbox,
                submissions_before + 1,
                "the helper's batch never reached the queue",
            );
            let releasing =
                scope.spawn(|| release_through_the_escalate_op(&sandbox, &helper, &kernel_id));
            let releasing_since = std::time::Instant::now();
            while !releasing.is_finished() && releasing_since.elapsed() < A_RELEASE_ANSWERS_WITHIN {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let answered_while_the_batch_was_held = releasing.is_finished();
            let alive_while_the_batch_was_held = own_kernel.upgrade().is_some();
            gpu.let_go();
            let dispatched = dispatching.join().expect("the dispatch's thread");
            assert!(
                matches!(dispatched, EscalateResponse::Ok(_)),
                "{dispatched:?}"
            );
            (
                releasing.join().expect("the release's thread"),
                answered_while_the_batch_was_held,
                alive_while_the_batch_was_held,
            )
        });
    let_go_of_the_holds_once_the_gpu_work_so_far_completes(&sandbox);

    assert!(
        matches!(last_release, EscalateResponse::Ok(_)),
        "{last_release:?}"
    );
    assert!(
        answered_while_the_batch_was_held,
        "the helper's last release waited for the GPU to run its batch"
    );
    assert!(
        alive_while_the_batch_was_held,
        "the helper's own kernel was freed while its batch dispatching it was still held on the \
         GPU"
    );
    assert!(
        own_kernel.upgrade().is_none(),
        "the helper's own kernel outlived the batch that used it, after its last registration \
         went"
    );
    drop(held);
}
