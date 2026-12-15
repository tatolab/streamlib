// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the helper keeps of a retained program's batches goes away with the
//! batch: a dropped tick keeps nothing, and a tick the program stops waiting
//! for leaves no GPU times behind.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::retained_frame_program_under_test::{
    HelperDeclaringPrograms, RED, a_delta_of, a_draw, a_draw_pass, a_fixed_square, a_program,
    a_surface,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExportedTexture, EscalateRequestFrameProgramResource,
    EscalateRequestTextureShapeDeclared,
};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::FrameProgramTickOutcome;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// The GPU, held back behind a host timeline from the next list submitted
/// on it, until the guard lets it go.
pub(super) struct GpuHeldBack {
    host_device: Arc<crate::vulkan::rhi::HostVulkanDevice>,
    gate: Arc<HostVulkanTimelineSemaphore>,
}

impl GpuHeldBack {
    pub(super) fn holding_the_next_list_of(helper: &HelperDeclaringPrograms) -> Self {
        let host = helper.sandbox.host_inner();
        let host_device = Arc::clone(&host.device().inner);
        let gate = Arc::new(
            HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
        );
        host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
        Self { host_device, gate }
    }

    pub(super) fn guard(&self) -> GpuLetGoOnDrop<'_> {
        GpuLetGoOnDrop {
            host_device: &self.host_device,
            timeline: &self.gate,
            let_go: false,
        }
    }
}

/// How long the test waits for the GPU, let go, to complete what it held.
const THE_GPU_CATCHES_UP_WITHIN: Duration = Duration::from_secs(10);

/// Read the completion of each of the helper's lists until none it handed
/// off at its submit runs, within [`THE_GPU_CATCHES_UP_WITHIN`].
pub(super) fn read_until_no_list_runs(helper: &HelperDeclaringPrograms) {
    let waiting_since = Instant::now();
    loop {
        helper
            .registry
            .read_the_completion_of_each_pass_list_handed_off(helper.sandbox.host_inner())
            .expect("the helper's lists complete");
        if helper
            .registry
            .pass_lists_of_the_helper()
            .batches_still_running()
            == 0
        {
            return;
        }
        assert!(
            waiting_since.elapsed() < THE_GPU_CATCHES_UP_WITHIN,
            "the helper's lists never completed once the GPU was let go"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A tick finding every slot of a node output pool it exports through held
/// is answered so, and neither it nor any other dropped tick leaves its
/// batch kept for its program: once every earlier tick's GPU times were
/// carried, the helper keeps none.
///
/// Red with each batch kept for its program as it is numbered: every
/// dropped tick's batch is kept, though no submission of it ever completes.
#[test]
fn a_tick_finding_every_export_slot_held_is_answered_so_and_keeps_nothing() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "held_exporter",
        GpuContextLimitedAccess::new(gpu),
    );
    let kept = helper.declare_ok(a_program(
        "held exporter",
        vec![EscalateRequestFrameProgramResource::Export(
            EscalateRequestExportedTexture {
                output_pool_key: "held-out".to_string(),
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
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    let host = helper.sandbox.host_inner();
    let mut claims = Vec::new();
    let mut tick = 0;
    let dropped = loop {
        tick += 1;
        assert!(
            tick <= 64,
            "the pool never ran out of slots its readers hold"
        );
        let answered = helper.tick(&a_delta_of(&kept, tick));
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
            other => break (other, answered),
        }
    };
    assert_eq!(
        dropped.0,
        Some(FrameProgramTickOutcome::EveryOutputSlotHeld),
        "{:?}",
        dropped.1
    );
    for later in 1..=3 {
        assert_eq!(
            helper.tick(&a_delta_of(&kept, tick + later)).outcome(),
            Some(FrameProgramTickOutcome::EveryOutputSlotHeld)
        );
    }
    let _ = host.device().inner.wait_idle();
    read_until_no_list_runs(&helper);
    let last = helper.tick(&a_delta_of(&kept, tick + 4));
    assert_eq!(
        last.outcome(),
        Some(FrameProgramTickOutcome::EveryOutputSlotHeld)
    );
    assert_eq!(
        helper
            .registry
            .pass_lists_of_the_helper()
            .batches_kept_for_their_programs(),
        0,
        "no batch of the program is kept once its ticks' GPU times were carried"
    );
    drop(claims);
}

/// A tick its program stops waiting for the GPU times of, as one past the
/// ticks it keeps waiting for, leaves nothing kept for the program: not
/// while its submission runs, and not once it completes.
///
/// Red with only completed batches forgotten: the running batch's GPU times
/// are kept for the program as it completes, and nothing ever takes them.
#[test]
fn a_tick_its_program_stops_waiting_for_leaves_no_gpu_times_behind() {
    let helper = HelperDeclaringPrograms::of_the_node("forgetting_node");
    let _target = picture_whose_writes_signal(&helper.sandbox, "forgotten-target");
    let kept = helper.declare_ok(a_program(
        "forgetting",
        vec![a_surface("forgotten-target")],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    let kept_for_the_program = || {
        helper
            .registry
            .pass_lists_of_the_helper()
            .batches_kept_for_their_programs()
    };
    let held_back = GpuHeldBack::holding_the_next_list_of(&helper);
    let mut gpu_held = held_back.guard();
    let held = helper.tick_ran(&a_delta_of(&kept, 1));
    assert_eq!(held.outcome(), Some(FrameProgramTickOutcome::Submitted));
    assert_eq!(
        kept_for_the_program(),
        1,
        "the running tick's batch is kept"
    );

    helper
        .registry
        .frame_programs_of_the_helper()
        .stop_waiting_for_the_gpu_times_of_every_tick(
            kept.program_id,
            &mut helper.registry.pass_lists_of_the_helper(),
        );
    assert_eq!(
        kept_for_the_program(),
        0,
        "a tick no longer waited for keeps nothing"
    );

    gpu_held.let_go();
    read_until_no_list_runs(&helper);
    assert_eq!(
        kept_for_the_program(),
        0,
        "the completed batch's GPU times are kept for no one"
    );
}
