// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper that lets go of a tensor it holds a writable view of, with no end
//! of its rewrite ordered, as a dropped handle does, ends the rewrite in the
//! engine all the same: releasing a one-off forgets it, and so does every
//! check-out of a pool frame being let go of, so a batch reading the frame is
//! answered at its submit again and the frame is not held for the rewrite.

use super::a_picture_handed_off_at_its_submit_tests::{
    AHelperReadingATensor, assert_the_batch_waited_on_the_gpu_while_held_back,
    picture_whose_writes_signal,
};
use super::a_tensor_rewritten_while_a_batch_reads_it_tests::{
    a_read_of_the_tensor_held_back_on_the_gpu, a_rewrite_ordered,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestReleaseHandle, EscalateStorageBufferRewrite,
};
use crate::core::test_support::LiveSurfaceShareServiceForATest;

/// A one-off tensor whose rewrite began is released with no end ordered:
/// the release ends the rewrite.
#[test]
fn releasing_a_one_off_tensor_written_outside_the_engine_ends_its_rewrite() {
    let sandbox = a_gpu_sandbox();
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-beside-a-released-tensor");
    let helper = AHelperReadingATensor::drawing_over(&sandbox, "picture-beside-a-released-tensor");
    let tensor = sandbox
        .host_inner()
        .resolve_buffer_from_the_parent_wide_map_by_surface_id(&helper.tensor_surface_id)
        .expect("the tensor resolves");
    let begun = a_rewrite_ordered(
        &sandbox,
        &helper.registry,
        "rewrite-begins",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );
    let written_once_begun = helper
        .registry
        .hold_the_helper_buffers()
        .is_written_outside_the_engine(&tensor);

    let released = answered(
        &sandbox,
        &helper.registry,
        EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
            request_id: "release-the-tensor".to_string(),
            handle_id: helper.tensor_surface_id.clone(),
        }),
    );
    let written_once_released = helper
        .registry
        .hold_the_helper_buffers()
        .is_written_outside_the_engine(&tensor);

    assert!(matches!(begun, EscalateResponse::Ok(_)), "{begun:?}");
    assert!(matches!(released, EscalateResponse::Ok(_)), "{released:?}");
    assert!(written_once_begun, "the begun rewrite is not noted");
    assert!(
        !written_once_released,
        "the released tensor is still noted written outside the engine"
    );
}

/// A frame of a node output pool the helper holds checked out, whose
/// rewrite began, makes a batch reading it wait; once its last check-out is
/// let go of, with no end ordered, a batch reading it is answered at its
/// submit.
#[test]
fn letting_go_of_a_pool_frame_written_outside_the_engine_ends_its_rewrite() {
    let gpu = a_gpu();
    let live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-beside-a-let-go-pool-frame");
    let helper = AHelperReadingATensor::drawing_over_a_frame_of_the_pool(
        &sandbox,
        "picture-beside-a-let-go-pool-frame",
        "let-go-tensors",
    );
    let holder = live_service.check_out_leases().mint_holder_id();
    live_service
        .check_out_leases()
        .record_check_out_lease(&helper.tensor_surface_id, holder)
        .expect("the helper checks the frame out");
    let begun = a_rewrite_ordered(
        &sandbox,
        &helper.registry,
        "rewrite-begins",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );

    let read_while_held = a_read_of_the_tensor_held_back_on_the_gpu(&sandbox, &helper, "frame-1");
    live_service
        .check_out_leases()
        .release_one_check_out_lease(&helper.tensor_surface_id, holder)
        .expect("the helper lets the frame go");
    let read_once_let_go = a_read_of_the_tensor_held_back_on_the_gpu(&sandbox, &helper, "frame-2");

    assert!(matches!(begun, EscalateResponse::Ok(_)), "{begun:?}");
    assert_the_batch_waited_on_the_gpu_while_held_back(
        read_while_held,
        "the batch reading a pool frame the helper writes outside the engine was answered \
         before the GPU read it",
    );
    assert!(
        matches!(read_once_let_go, EscalateResponse::Ok(_)),
        "the batch reading a pool frame the helper let go of was not answered at its submit: \
         {read_once_let_go:?}"
    );
}
