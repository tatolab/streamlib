// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper that lets go of a tensor it holds a writable view of, with no end
//! of its rewrite ordered, as a dropped handle does, ends the rewrite in the
//! engine all the same: releasing a one-off forgets it, and so does every
//! check-out of a pool frame being let go of, so a batch reading the frame is
//! answered at its submit again and the frame is not held for the rewrite.

use std::cell::Cell;
use std::sync::Arc;

use super::a_tensor_rewritten_while_a_batch_reads_it_tests::{
    a_read_of_the_tensor_held_back_on_the_gpu, a_rewrite_ordered,
};
use super::batches_held_back_under_test::{
    AHelperReadingATensor, a_picture_no_other_process_reads,
    assert_the_batch_waited_on_the_gpu_while_held_back,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestReleaseHandle, EscalateStorageBufferRewrite,
};
use crate::core::context::{GpuPoolClaimTable, GpuPoolClaimantColumn};
use crate::core::rhi::split_pool_slot_and_frame_generation;
use crate::core::test_support::LiveSurfaceShareServiceForATest;

/// A one-off tensor whose rewrite began is released with no end ordered:
/// the release ends the rewrite.
#[test]
fn releasing_a_one_off_tensor_written_outside_the_engine_ends_its_rewrite() {
    let sandbox = a_gpu_sandbox();
    let _picture = a_picture_no_other_process_reads(&sandbox, "picture-beside-a-released-tensor");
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
    let written_once_begun = tensor
        .host_inner()
        .batches_and_rewrites()
        .is_being_rewritten();

    let released = answered(
        &sandbox,
        &helper.registry,
        EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
            request_id: "release-the-tensor".to_string(),
            handle_id: helper.tensor_surface_id.clone(),
        }),
    );
    let written_once_released = tensor
        .host_inner()
        .batches_and_rewrites()
        .is_being_rewritten();

    assert!(matches!(begun, EscalateResponse::Ok(_)), "{begun:?}");
    assert!(matches!(released, EscalateResponse::Ok(_)), "{released:?}");
    assert!(written_once_begun, "the begun rewrite is not noted");
    assert!(
        !written_once_released,
        "the released tensor is still noted written outside the engine"
    );
}

/// A frame of a node output pool the helper writes outside the engine,
/// which the helper holds as `held_by` holds it: a batch reading it waits
/// while it is held, and once `let_go` lets it go, with no end ordered, a
/// batch reading it, of another helper or this one, is answered at its submit.
fn a_pool_frame_written_outside_the_engine_is_waited_on_until_let_go(
    label: &str,
    held_by: impl FnOnce(&LiveSurfaceShareServiceForATest, &str),
    let_go: impl FnOnce(&LiveSurfaceShareServiceForATest, &str),
) {
    let gpu = a_gpu();
    let live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let picture = format!("picture-beside-a-{label}");
    let _picture = a_picture_no_other_process_reads(&sandbox, &picture);
    let helper = AHelperReadingATensor::drawing_over_a_frame_of_the_pool(&sandbox, &picture, label);
    let another = helper.another_helper_reading_the_same_tensor(&sandbox);
    held_by(&live_service, &helper.tensor_surface_id);
    let begun = a_rewrite_ordered(
        &sandbox,
        &helper.registry,
        "rewrite-begins",
        &helper.tensor_surface_id,
        EscalateStorageBufferRewrite::Begins,
    );

    let read_while_held = a_read_of_the_tensor_held_back_on_the_gpu(&sandbox, &helper, "frame-1");
    let_go(&live_service, &helper.tensor_surface_id);
    // The other helper's first: the writer's own batch forgets its rewrite.
    let anothers_read_once_let_go =
        a_read_of_the_tensor_held_back_on_the_gpu(&sandbox, &another, "frame-2");
    let read_once_let_go = a_read_of_the_tensor_held_back_on_the_gpu(&sandbox, &helper, "frame-3");

    assert!(matches!(begun, EscalateResponse::Ok(_)), "{begun:?}");
    assert_the_batch_waited_on_the_gpu_while_held_back(
        read_while_held,
        "the batch reading a pool frame the helper holds and writes outside the engine was \
         answered before the GPU read it",
    );
    assert!(
        matches!(anothers_read_once_let_go, EscalateResponse::Ok(_)),
        "another helper's batch reading a pool frame its writer let go of was not answered at its \
         submit: {anothers_read_once_let_go:?}"
    );
    assert!(
        matches!(read_once_let_go, EscalateResponse::Ok(_)),
        "the batch reading a pool frame the helper let go of was not answered at its submit: \
         {read_once_let_go:?}"
    );
}

/// The claim a helper holds a frame of its own node output pool by, as its
/// acquisition takes one on the frame's row: the row and its claimant column.
fn the_claim_on_the_frame(
    live_service: &LiveSurfaceShareServiceForATest,
    frame: &str,
) -> (Arc<GpuPoolClaimTable>, u32, u64) {
    let (pool_slot_key, generation) = split_pool_slot_and_frame_generation(frame)
        .expect("a pool frame names its slot and generation");
    let (table, row_index) = live_service
        .check_out_leases()
        .gpu_pool_claim_tables()
        .table_and_row_index_of_the_slot(pool_slot_key)
        .expect("a pool shared through the service leases its slot a claim table row");
    (table, row_index, generation)
}

const THE_HELPERS_CLAIMANT_COLUMN: usize = 0;

/// Held only by the claim on its row the helper's acquisition takes, with no
/// check-out, the frame's rewrite holds until the claim is let go.
#[test]
fn letting_go_of_the_claim_on_a_pool_frame_written_outside_the_engine_ends_its_rewrite() {
    let column = GpuPoolClaimantColumn::at(THE_HELPERS_CLAIMANT_COLUMN).expect("a claimant column");
    a_pool_frame_written_outside_the_engine_is_waited_on_until_let_go(
        "claimed-pool-frame",
        |live_service, frame| {
            let (table, row_index, generation) = the_claim_on_the_frame(live_service, frame);
            table.shared_rows().rows()[row_index as usize]
                .claim_frame(column, generation)
                .expect("the helper claims the frame its pool published");
        },
        |live_service, frame| {
            let (table, row_index, _) = the_claim_on_the_frame(live_service, frame);
            table.shared_rows().rows()[row_index as usize].release_frame_claim(column);
        },
    );
}

/// Held by a check-out of it, as a consumer's, the frame's rewrite holds
/// until the check-out is let go.
#[test]
fn letting_go_of_the_check_out_of_a_pool_frame_written_outside_the_engine_ends_its_rewrite() {
    let holder = Cell::new(None);
    a_pool_frame_written_outside_the_engine_is_waited_on_until_let_go(
        "checked-out-pool-frame",
        |live_service, frame| {
            let check_out_holder = live_service.check_out_leases().mint_holder_id();
            live_service
                .check_out_leases()
                .record_check_out_lease(frame, check_out_holder)
                .expect("the frame checks out");
            holder.set(Some(check_out_holder));
        },
        |live_service, frame| {
            live_service
                .check_out_leases()
                .release_one_check_out_lease(frame, holder.get().expect("a check-out"))
                .expect("the check-out is let go");
        },
    );
}
