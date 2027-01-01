// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the tests of a batch held back on the GPU share: the bound its waits
//! run out after, the draws it holds, and a helper whose draw reads a tensor
//! storage buffer another process may import.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestNodeOutputPool;
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, DeclaredKernel, KernelInterface, LoadOp, PassDeclaration, PassKind,
    PassStages, RasterDraw, RasterPass, ResourceAccess, StorageAccess,
};
use crate::core::context::{
    BoundKernel, BoundResource, PassListBoundForOneSubmission, TextureCrossProcessImportability,
};
use crate::core::rhi::DrawCall;

/// The side of every picture these batches draw.
pub(super) const SIDE: u32 = 64;

/// The bound on every wait of the engine on a batch's submission while the GPU
/// is held back, so a reader or a batch that waits on the GPU is seen refused
/// before the test lets the GPU go.
pub(super) const A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER: Duration = Duration::from_millis(200);

/// Longest a batch the test expects at the queue may take to reach it.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) const A_BATCH_REACHES_THE_QUEUE_WITHIN: Duration = Duration::from_secs(30);

/// A `SIDE`² color texture no other process imports, registered under
/// `surface_id` and held as long as the answer is: a batch drawing it has no
/// reader of the picture to wait for on any platform.
pub(super) fn a_picture_no_other_process_reads(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let picture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC)
                    .with_cross_process_importability(
                        TextureCrossProcessImportability::StaysInTheAllocatingProcess,
                    ),
            )?;
            full.host_inner()
                .register_texture_staying_in_the_allocating_process(
                    surface_id,
                    picture.texture_clone(),
                );
            Ok(picture)
        })
        .expect("a picture no other process reads")
}

/// A draw of the full-screen triangle of `kernel_id` into `target_surface_id`.
pub(super) fn drawing_into(
    request_id: &str,
    kernel_id: &str,
    target_surface_id: &str,
) -> DrawRequest {
    let mut run = make_run_req(request_id, kernel_id, target_surface_id);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run
}

/// Each `(kernel id, frame number)` drawing that frame number over a picture.
pub(super) fn kernels_drawing_frames(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    frame_numbers: &[u8],
) -> Vec<String> {
    frame_numbers
        .iter()
        .map(|&frame_number| {
            register_graphics_kernel_or_panic(
                sandbox,
                registry,
                register_from_slang(
                    &format!("handed-off-frame-{frame_number}"),
                    &frame_number_fragment_slang(frame_number),
                ),
            )
            .handle_id
        })
        .collect()
}

/// Refuse `response` unless it is the refusal of a batch whose wait on the
/// GPU ran out while the GPU was held back: a batch that handed off at its
/// submit instead answers Ok, and `what_handing_off_did` says what that broke.
pub(super) fn assert_the_batch_waited_on_the_gpu_while_held_back(
    response: EscalateResponse,
    what_handing_off_did: &str,
) {
    match response {
        EscalateResponse::Err(refusal) => assert!(
            refusal.message.contains("for GPU work it depends on"),
            "the batch held back was refused for another reason: {}",
            refusal.message
        ),
        handed_off => panic!("{what_handing_off_did}: {handed_off:?}"),
    }
}

/// A tensor storage buffer `scores` a draw binds, read into the red channel.
pub(super) const STORAGE_BUFFER_READ_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] StructuredBuffer<int> scores;
float4 main(float4 position : SV_Position) : SV_Target {
    return float4(float(scores[0] & 255) / 255.0, 0.0, 0.0, 1.0);
}
";

/// A helper drawing over a picture beside a tensor storage buffer it acquired
/// and its draw reads, which another process may import.
pub(super) struct AHelperReadingATensor {
    pub(super) registry: Arc<EscalateHandleRegistry>,
    pub(super) tensor_surface_id: String,
    kernel_id: String,
    picture_surface_id: String,
}

impl AHelperReadingATensor {
    /// A helper that acquired a one-off tensor and registered a kernel reading
    /// it, drawing over `picture_surface_id`.
    pub(super) fn drawing_over(
        sandbox: &GpuContextLimitedAccess,
        picture_surface_id: &str,
    ) -> Self {
        Self::acquiring(sandbox, picture_surface_id, None)
    }

    /// As [`Self::drawing_over`], the tensor a frame of the node output pool
    /// `pool_key` instead.
    pub(super) fn drawing_over_a_frame_of_the_pool(
        sandbox: &GpuContextLimitedAccess,
        picture_surface_id: &str,
        pool_key: &str,
    ) -> Self {
        let node_output_pool = EscalateRequestNodeOutputPool {
            pool_key: pool_key.to_string(),
            rotation_depth: 1,
        };
        Self::acquiring(sandbox, picture_surface_id, Some(node_output_pool))
    }

    /// The helper acquires a tensor carrying no completion timeline, as on a
    /// device that exports none, so the engine orders a rewrite of it by
    /// waiting for the batches reading it.
    fn acquiring(
        sandbox: &GpuContextLimitedAccess,
        picture_surface_id: &str,
        node_output_pool: Option<EscalateRequestNodeOutputPool>,
    ) -> Self {
        let registry = EscalateHandleRegistry::new();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        sandbox
            .host_inner()
            .have_tensors_acquired_carry_no_completion_timeline();
        let storage = answered(
            sandbox,
            &registry,
            EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
                request_id: "acquire-tensor".to_string(),
                dtype: "int32".to_string(),
                shape: vec![4],
                node_output_pool,
            }),
        );
        let EscalateResponse::Ok(storage) = storage else {
            panic!("acquiring a tensor storage buffer failed: {storage:?}");
        };
        Self::reading(sandbox, registry, storage.handle_id, picture_surface_id)
    }

    /// Another helper, which acquired nothing, drawing over the same picture
    /// and reading the same tensor.
    pub(super) fn another_helper_reading_the_same_tensor(
        &self,
        sandbox: &GpuContextLimitedAccess,
    ) -> Self {
        Self::reading(
            sandbox,
            EscalateHandleRegistry::new(),
            self.tensor_surface_id.clone(),
            &self.picture_surface_id,
        )
    }

    fn reading(
        sandbox: &GpuContextLimitedAccess,
        registry: Arc<EscalateHandleRegistry>,
        tensor_surface_id: String,
        picture_surface_id: &str,
    ) -> Self {
        let kernel_id = register_graphics_kernel_or_panic(
            sandbox,
            &registry,
            register_from_slang("reading-a-tensor", STORAGE_BUFFER_READ_FRAGMENT_SLANG),
        )
        .handle_id;
        Self {
            registry,
            tensor_surface_id,
            kernel_id,
            picture_surface_id: picture_surface_id.to_string(),
        }
    }

    /// A draw over the picture reading the tensor.
    pub(super) fn drawing(&self, request_id: &str) -> DrawRequest {
        let mut drawing = drawing_into(request_id, &self.kernel_id, &self.picture_surface_id);
        drawing.bindings = vec![DrawBindingUnderTest {
            element: 0,
            kind: EscalateGraphicsBindingKind::StorageBuffer,
            name: "scores".to_string(),
            surface_uuid: self.tensor_surface_id.clone(),
        }];
        drawing
    }

    /// As [`Self::drawing`], bound and ready to lower.
    pub(super) fn draw_bound(
        &self,
        sandbox: &GpuContextLimitedAccess,
    ) -> PassListBoundForOneSubmission {
        let host = sandbox.host_inner();
        let kernel = self
            .registry
            .graphics_kernel_the_helper_draws(host, &self.kernel_id)
            .expect("the helper draws the kernel it registered");
        let mut bound = PassListBoundForOneSubmission::default();
        let kernel_id =
            bound.bind_the_kernel(&self.kernel_id, BoundKernel::Graphics(Arc::clone(&kernel)));
        let picture = bound.resource_of_the_surface(
            &self.picture_surface_id,
            BoundResource::Texture(
                host.resolve_texture_registration_by_surface_id(
                    &self.picture_surface_id,
                    None,
                    0,
                    0,
                )
                .expect("the picture resolves"),
            ),
        );
        let tensor = bound.resource_of_the_surface(
            &self.tensor_surface_id,
            BoundResource::StorageBuffer(
                host.resolve_buffer_from_the_parent_wide_map_by_surface_id(&self.tensor_surface_id)
                    .expect("the tensor resolves"),
            ),
        );
        bound
            .push(PassDeclaration {
                name: "read the tensor".to_string(),
                kind: PassKind::Raster(RasterPass {
                    draws: None,
                    kernel: DeclaredKernel {
                        kernel_id,
                        interface: Arc::new(KernelInterface::of_graphics_kernel_bindings(
                            &kernel.bindings(),
                        )),
                    },
                    draw: RasterDraw::Draw(DrawCall {
                        vertex_count: 3,
                        instance_count: 1,
                        first_vertex: 0,
                        first_instance: 0,
                        viewport: None,
                        scissor: None,
                    }),
                    index_ranges: None,
                    meshes: None,
                    extent: (SIDE, SIDE),
                    push_constants: Vec::new(),
                    uniform_buffers: Vec::new(),
                }),
                accesses: vec![
                    ResourceAccess::target(
                        picture,
                        AccessUsage::ColorTarget { location: 0 },
                        LoadOp::Clear(ClearValue::Color([0.0; 4])),
                    ),
                    ResourceAccess::of(
                        tensor,
                        AccessUsage::StorageBuffer {
                            binding: 0,
                            access: StorageAccess::Read,
                        },
                        PassStages::FRAGMENT_SHADER,
                    ),
                ],
            })
            .expect("the draw is declared");
        bound
    }
}
