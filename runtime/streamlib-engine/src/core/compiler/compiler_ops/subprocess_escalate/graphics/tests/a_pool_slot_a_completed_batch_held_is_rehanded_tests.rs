// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A slot of a node output pool that only a batch answered at its submit
//! holds is the producer's again once that batch's submission completes: the
//! next acquire from the pool reuses it, with no other list of the helper in
//! between to let go of what the batch held.

use std::time::Duration;

use super::a_batch_writing_a_shared_storage_buffer_tests::the_completion_timeline_of_the_tensor;
use super::a_retained_program_s_imported_storage_buffer_tests::a_dispatch;
use super::retained_frame_program_under_test::{
    HelperDeclaringPrograms, a_compute_kernel, a_program,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestFrameProgramResource, EscalateRequestNodeOutputPool,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseGpuPoolSlotFrame;
use crate::core::test_support::LiveSurfaceShareServiceForATest;

/// Writes each of the four scores of the tensor it binds its index.
const FILL_THE_SCORES_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<int> scores;
[numthreads(4, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    scores[invocation.x] = int(invocation.x);
}
";

/// The frames the pool rotates through before it reuses a slot.
const ROTATION_DEPTH: u32 = 2;

/// The next frame of the helper's tensor pool `scores`, by its id and its
/// pool slot.
fn the_next_scores(helper: &HelperDeclaringPrograms) -> (String, EscalateResponseGpuPoolSlotFrame) {
    let response = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
            dtype: "int32".to_string(),
            node_output_pool: Some(EscalateRequestNodeOutputPool {
                pool_key: "scores".to_string(),
                rotation_depth: ROTATION_DEPTH,
            }),
            request_id: "acquire the next scores".to_string(),
            shape: vec![4],
        }),
    );
    let EscalateResponse::Ok(acquired) = response else {
        panic!("acquiring the next scores was refused: {response:?}");
    };
    let frame = acquired
        .gpu_pool_slot_frame
        .expect("a frame of a pool whose slots lease claim-table rows names its row");
    (acquired.handle_id, frame)
}

/// The pool's every slot is filled by a one-shot dispatch writing its tensor,
/// which carries a completion timeline, so each is answered at its submit and
/// what it binds is held until its submission completes. Once the GPU has run
/// them, the next acquire, with no list in between, reuses one of those
/// slots rather than allocating another.
///
/// Fail-without-fix: leave the holds of completed batches to the next list,
/// and the next acquire finds every slot held and allocates a fresh one.
#[test]
fn a_slot_only_a_completed_batch_held_is_rehanded_to_its_producer() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "scores_filler",
        GpuContextLimitedAccess::new(gpu),
    );
    let fill = a_compute_kernel(&helper, FILL_THE_SCORES_SLANG);
    let mut filled = Vec::new();
    for _ in 0..ROTATION_DEPTH {
        let (handle_id, frame) = the_next_scores(&helper);
        let completion_timeline =
            the_completion_timeline_of_the_tensor(&helper.sandbox, &handle_id);
        let mut one_shot = a_program(
            "unused",
            vec![EscalateRequestFrameProgramResource::SurfaceId(
                handle_id.clone(),
            )],
            vec![a_dispatch(&fill, &[("scores", 0)])],
            Vec::new(),
        );
        one_shot.program = None;
        let response = answered(
            &helper.sandbox,
            &helper.registry,
            EscalateRequest::DeclareFrameProgram(one_shot),
        );
        let EscalateResponse::Ok(answered_at_its_submit) = response else {
            panic!("filling the scores was refused: {response:?}");
        };
        let value: u64 = answered_at_its_submit
            .tensor_completions_after_the_run
            .iter()
            .flatten()
            .find(|completion| completion.surface_id == handle_id)
            .expect("the fill is answered at its submit, naming its value on the tensor")
            .timeline_value
            .parse()
            .expect("a decimal timeline value");
        completion_timeline
            .wait_for_the_write_signaling_at_most(value, Duration::from_secs(10))
            .expect("the GPU runs the fill");
        filled.push(frame);
    }
    // A batch's holds are let go of once its queue value is reached; a host
    // can see its tensor value land before that, so the tensor's value alone
    // does not make the batch completed.
    helper
        .sandbox
        .host_inner()
        .device()
        .inner
        .wait_idle()
        .expect("the GPU finishes every fill");

    let (_, next) = the_next_scores(&helper);

    assert!(
        filled
            .iter()
            .any(|frame| (frame.pool.as_str(), frame.slot) == (next.pool.as_str(), next.slot)),
        "the next acquire was handed slot {} rather than one of the {} slots whose batches \
         completed",
        next.slot,
        filled.len()
    );
}
