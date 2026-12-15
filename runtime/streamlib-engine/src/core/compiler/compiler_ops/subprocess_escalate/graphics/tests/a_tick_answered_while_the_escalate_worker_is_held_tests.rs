// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tick of a retained frame program is answered on the bridge's frame
//! program worker while a request the helper sent before it still runs on
//! the bridge's escalate worker.

use std::sync::Arc;
use std::time::Duration;

use super::a_picture_handed_off_at_its_submit_tests::{
    drawing_into, kernels_drawing_frames, picture_whose_writes_signal,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_bridge::{
    BridgeWithAFrameProgramChannel, a_stale_delta_of, the_helpers_side_of,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::iceoryx2::FrameProgramTickOutcome;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// How long the test looks for an answer the held request must not have.
const A_HELD_REQUEST_IS_UNANSWERED_FOR: Duration = Duration::from_millis(300);

/// Longest the tick sent behind the held request waits for its answer.
const THE_TICK_IS_ANSWERED_WITHIN: Duration = Duration::from_secs(2);

/// A `wait_device_idle` sent over the bridge's socket while a batch is held
/// back on the GPU holds the escalate worker until the GPU is let go; a
/// tick handed over on the frame program channel meanwhile is answered.
///
/// Fail-without-fix: run each tick in turn with the escalate worker's
/// requests, as a tick routed through its queue runs, and the tick waits
/// behind the held request until its wait runs out.
#[test]
fn a_tick_is_answered_while_a_request_sent_before_it_still_runs_on_the_escalate_worker() {
    let sandbox = a_gpu_sandbox();
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let mut bridge = BridgeWithAFrameProgramChannel::over(sandbox.clone());
    let declared = bridge.declare_an_empty_program("held");
    let helper = the_helpers_side_of(declared.channel.clone());

    let registry_drawing_the_held_batch = EscalateHandleRegistry::new();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "held-while-a-tick-runs");
    let frames = kernels_drawing_frames(&sandbox, &registry_drawing_the_held_batch, &[1]);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    let drawn = draw(
        &sandbox,
        &registry_drawing_the_held_batch,
        drawing_into("held", &frames[0], "held-while-a-tick-runs"),
    );
    assert!(matches!(drawn, EscalateResponse::Ok(_)), "{drawn:?}");

    bridge.send_from_the_helper(&serde_json::json!({
        "rpc": "escalate_request",
        "op": "wait_device_idle",
        "request_id": "r-held",
    }));
    bridge
        .helper_end_reader
        .get_ref()
        .set_read_timeout(Some(A_HELD_REQUEST_IS_UNANSWERED_FOR))
        .expect("a short read timeout");
    assert!(
        bridge.read_at_the_helper().is_err(),
        "the request waiting on the held GPU was answered before the GPU was let go"
    );

    let answered = helper
        .send_a_delta_and_wait_for_its_answer(
            a_stale_delta_of(&declared, 1),
            THE_TICK_IS_ANSWERED_WITHIN,
        )
        .expect("the tick is answered while the escalate worker is held");
    assert_eq!(
        answered.outcome(),
        Some(FrameProgramTickOutcome::StaleEpoch)
    );

    gpu.let_go();
    bridge
        .helper_end_reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("a read timeout");
    let held_reply = bridge
        .read_at_the_helper()
        .expect("the held request is answered once the GPU is let go");
    assert_eq!(held_reply["request_id"], "r-held");
    gpu.drain();
    bridge.tear_down();
}
