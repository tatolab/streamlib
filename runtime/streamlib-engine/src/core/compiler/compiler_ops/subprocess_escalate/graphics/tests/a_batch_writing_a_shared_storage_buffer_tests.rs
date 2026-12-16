// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch that draws and dispatches a kernel writing a tensor storage buffer
//! another process may import is answered only once the GPU has run it,
//! though the picture it draws carries a completion timeline: a storage
//! buffer carries none, so the batch's own wait is all that orders a reader
//! of the tensor in another process after the write.

use std::sync::Arc;

use super::a_picture_handed_off_at_its_submit_tests::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, assert_the_batch_waited_on_the_gpu_while_held_back,
    drawing_into, kernels_drawing_frames, picture_whose_writes_signal,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::compute::handle_register_compute_kernel;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestDispatchPass, EscalateRequestDispatchPassBinding,
    EscalateRequestFrameProgramResource, EscalateRequestPass, EscalateRequestRegisterComputeKernel,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// Writes each of the four scores of the tensor it binds its index.
const FILL_THE_SCORES_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<int> scores;
[numthreads(4, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    scores[invocation.x] = int(invocation.x);
}
";

/// A batch drawing frame 1 into a picture whose writes signal a completion
/// timeline, then dispatching a kernel that fills a tensor the helper
/// acquired, is held back on the GPU: it is refused once its wait runs out,
/// so it waited for the GPU before its reply. Let go, the same batch is
/// answered.
#[test]
fn a_batch_writing_a_storage_buffer_another_process_may_import_waits_for_the_gpu() {
    let sandbox = a_gpu_sandbox();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-beside-a-filled-tensor");
    let registry = EscalateHandleRegistry::new();
    let tensor = answered(
        &sandbox,
        &registry,
        EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
            request_id: "acquire-tensor".to_string(),
            dtype: "int32".to_string(),
            shape: vec![4],
            node_output_pool: None,
        }),
    );
    let EscalateResponse::Ok(tensor) = tensor else {
        panic!("acquiring a tensor storage buffer failed: {tensor:?}");
    };
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1]);
    let fill_kernel_id = match handle_register_compute_kernel(
        &sandbox,
        &registry,
        "register-the-fill".to_string(),
        EscalateRequestRegisterComputeKernel {
            samplers: Vec::new(),
            bindings: Vec::new(),
            push_constant_size: 0,
            request_id: "register-the-fill".to_string(),
            source: FILL_THE_SCORES_SLANG.to_string(),
            stage: "compute".to_string(),
            entry_point: String::new(),
            spv_hex: String::new(),
        },
    ) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("registering the fill kernel failed: {other:?}"),
    };
    let drawing_and_filling = |request_id: &str| {
        let batch = batch_under_test_of(
            request_id,
            vec![drawing_into(
                request_id,
                &frames[0],
                "picture-beside-a-filled-tensor",
            )],
        );
        let EscalateRequest::DeclareFrameProgram(mut list) = frame_program_of(batch) else {
            unreachable!("a list under test is a declare_frame_program op")
        };
        list.resources
            .push(EscalateRequestFrameProgramResource::SurfaceId(
                tensor.handle_id.clone(),
            ));
        let tensor_resource =
            u32::try_from(list.resources.len() - 1).expect("a handful of resources");
        list.passes
            .push(EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
                name: Some("fill the scores".to_string()),
                kernel_id: fill_kernel_id.clone(),
                bindings: vec![EscalateRequestDispatchPassBinding {
                    kind: EscalateComputeBindingKind::StorageBuffer,
                    name: "scores".to_string(),
                    resource: tensor_resource,
                }],
                group_count_x: 1,
                group_count_y: 1,
                group_count_z: 1,
                push_constants_hex: String::new(),
                enable_bit: None,
                slots: Default::default(),
            }));
        answered(
            &sandbox,
            &registry,
            EscalateRequest::DeclareFrameProgram(list),
        )
    };

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_every_compute_batch_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let while_held_back = drawing_and_filling("fill-1");
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    let once_let_go = drawing_and_filling("fill-2");

    assert_the_batch_waited_on_the_gpu_while_held_back(
        while_held_back,
        "the batch writing a tensor another process may import was answered before the GPU \
         wrote it",
    );
    assert!(
        matches!(once_let_go, EscalateResponse::Ok(_)),
        "{once_let_go:?}"
    );
}
