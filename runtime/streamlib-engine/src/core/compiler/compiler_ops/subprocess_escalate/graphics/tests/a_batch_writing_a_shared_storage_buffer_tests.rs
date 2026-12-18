// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch that draws and dispatches a kernel writing a tensor storage buffer
//! another process may import, where the tensor carries no completion
//! timeline, as on a device that exports none, is answered only once the GPU
//! has run it, though the picture it draws carries one: the batch's own wait
//! is all that orders a reader of the tensor in another process after the
//! write.

use std::sync::Arc;

use super::a_picture_handed_off_at_its_submit_tests::{
    A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, assert_the_batch_waited_on_the_gpu_while_held_back,
    drawing_into, kernels_drawing_frames, picture_whose_writes_signal,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::compute::handle_register_compute_kernel;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestDeclareFrameProgram, EscalateRequestDispatchPass,
    EscalateRequestDispatchPassBinding, EscalateRequestFrameProgramResource, EscalateRequestPass,
    EscalateRequestRegisterComputeKernel,
};
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// Writes each of the four scores of the tensor it binds its index.
const FILL_THE_SCORES_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<int> scores;
[numthreads(4, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    scores[invocation.x] = int(invocation.x);
}
";

/// A helper that acquired a tensor and registered a kernel drawing frame 1
/// into a picture whose writes signal a completion timeline, and one filling
/// the tensor.
pub(super) struct AHelperDrawingAndFillingATensor {
    pub(super) registry: Arc<EscalateHandleRegistry>,
    pub(super) tensor_surface_id: String,
    picture_surface_id: String,
    frame_kernel_id: String,
    fill_kernel_id: String,
}

/// The completion timeline the tensor the parent-wide map holds under
/// `surface_id` carries: the one its acquisition gave it where the device
/// exports one, and otherwise one given it now, which crosses to no helper.
pub(super) fn the_completion_timeline_of_the_tensor(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> Arc<SurfaceCompletionTimeline> {
    let tensor = sandbox
        .host_inner()
        .buffer_of_the_slot_in_the_parent_wide_map(surface_id)
        .expect("the helper's tensor is in the parent-wide map");
    if tensor.completion_timeline().is_none() {
        let produce_done = sandbox
            .host_inner()
            .create_timeline_semaphore(0)
            .expect("a timeline");
        tensor
            .host_inner()
            .carry_a_completion_timeline(Arc::new(SurfaceCompletionTimeline::over(produce_done)))
            .expect("a tensor carrying no timeline takes one");
    }
    Arc::clone(
        tensor
            .completion_timeline()
            .expect("the tensor carries a completion timeline"),
    )
}

impl AHelperDrawingAndFillingATensor {
    /// The helper, its tensor carrying a completion timeline where
    /// `carries_a_completion_timeline`, its picture `picture_surface_id`.
    pub(super) fn acquiring(
        sandbox: &GpuContextLimitedAccess,
        picture_surface_id: &str,
        carries_a_completion_timeline: bool,
    ) -> Self {
        let registry = EscalateHandleRegistry::new();
        if !carries_a_completion_timeline {
            sandbox
                .host_inner()
                .have_tensors_acquired_carry_no_completion_timeline();
        }
        let tensor = answered(
            sandbox,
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
        let frames = kernels_drawing_frames(sandbox, &registry, &[1]);
        let fill_kernel_id = match handle_register_compute_kernel(
            sandbox,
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
        if carries_a_completion_timeline {
            the_completion_timeline_of_the_tensor(sandbox, &tensor.handle_id);
        }
        Self {
            registry,
            tensor_surface_id: tensor.handle_id,
            picture_surface_id: picture_surface_id.to_string(),
            frame_kernel_id: frames[0].clone(),
            fill_kernel_id,
        }
    }

    /// The helper's one-shot list drawing frame 1 and filling the tensor, as
    /// the op it sends.
    pub(super) fn drawing_and_filling(
        &self,
        request_id: &str,
    ) -> EscalateRequestDeclareFrameProgram {
        let batch = batch_under_test_of(
            request_id,
            vec![drawing_into(
                request_id,
                &self.frame_kernel_id,
                &self.picture_surface_id,
            )],
        );
        let EscalateRequest::DeclareFrameProgram(mut list) = frame_program_of(batch) else {
            unreachable!("a list under test is a declare_frame_program op")
        };
        list.resources
            .push(EscalateRequestFrameProgramResource::SurfaceId(
                self.tensor_surface_id.clone(),
            ));
        let tensor_resource =
            u32::try_from(list.resources.len() - 1).expect("a handful of resources");
        list.passes
            .push(EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
                name: Some("fill the scores".to_string()),
                kernel_id: self.fill_kernel_id.clone(),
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
        list
    }

    /// The helper's list drawing frame 1 and filling the tensor, answered.
    pub(super) fn draw_and_fill(
        &self,
        sandbox: &GpuContextLimitedAccess,
        request_id: &str,
    ) -> EscalateResponse {
        answered(
            sandbox,
            &self.registry,
            EscalateRequest::DeclareFrameProgram(self.drawing_and_filling(request_id)),
        )
    }
}

/// A batch drawing frame 1 into a picture whose writes signal a completion
/// timeline, then dispatching a kernel that fills a tensor the helper
/// acquired carrying no completion timeline, is held back on the GPU: it is
/// refused once its wait runs out, so it waited for the GPU before its reply.
/// Let go, the same batch is answered.
#[test]
fn a_batch_writing_a_storage_buffer_another_process_may_import_waits_for_the_gpu() {
    let sandbox = a_gpu_sandbox();
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "picture-beside-a-filled-tensor");
    let helper = AHelperDrawingAndFillingATensor::acquiring(
        &sandbox,
        "picture-beside-a-filled-tensor",
        false,
    );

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
    let while_held_back = helper.draw_and_fill(&sandbox, "fill-1");
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    let once_let_go = helper.draw_and_fill(&sandbox, "fill-2");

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
