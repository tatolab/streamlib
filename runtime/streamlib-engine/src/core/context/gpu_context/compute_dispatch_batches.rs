// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// One dispatch inside a batched recording, with its bindings already resolved
/// to registrations.
///
/// Resolution happens before the recording opens, on purpose: a name the shader
/// does not declare, or a surface this graph cannot resolve, is a caller
/// mistake, and refusing it while a command buffer is open would mean unwinding
/// one.
/// Owned rather than borrowing: a kernel and a registration are both opaque
/// `Arc` handles whose clone is a refcount bump, and a cloned registration
/// shares the very layout cell `update_layout` writes — so owning them costs a
/// few increments and spares the caller a second set of vectors to borrow from.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct BatchedComputeKernelDispatch {
    /// The kernel to bind and dispatch. A kernel appears in one batch at
    /// most as many times as it holds batch descriptor sets — see
    /// [`GpuContext::dispatch_compute_kernel_batch`].
    pub kernel: Arc<crate::vulkan::rhi::VulkanComputeKernel>,
    /// Every binding the kernel declares. Bindings do not persist on a kernel,
    /// so this is complete for each dispatch.
    pub bindings: Vec<BatchedComputeKernelDispatchBinding>,
    /// Push-constant payload for this dispatch alone — recorded into the
    /// command buffer, so consecutive dispatches of different kernels keep
    /// their own.
    pub push_constants: Vec<u8>,
    /// `vkCmdDispatch` groupCountX.
    pub group_count_x: u32,
    /// `vkCmdDispatch` groupCountY.
    pub group_count_y: u32,
    /// `vkCmdDispatch` groupCountZ.
    pub group_count_z: u32,
}

/// One resolved binding of a [`BatchedComputeKernelDispatch`].
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct BatchedComputeKernelDispatchBinding {
    /// Descriptor binding number the kernel declares this resource at.
    pub binding: u32,
    /// The surface bound there, as the kind the shader declares it.
    pub surface_bound_resource: SurfaceBoundKernelBindingResource,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl BatchedComputeKernelDispatchBinding {
    /// Stage this binding on `dispatch`, as the kind the shader declares it.
    ///
    /// The one place a binding kind becomes a descriptor write: every
    /// dispatch, batched or alone, records its writes through here.
    pub fn stage_into(
        &self,
        dispatch: &mut crate::vulkan::rhi::ComputeKernelDispatch<'_>,
    ) -> Result<()> {
        match &self.surface_bound_resource {
            SurfaceBoundKernelBindingResource::StorageImage(registration) => {
                dispatch.set_storage_image(self.binding, registration.texture())
            }
            SurfaceBoundKernelBindingResource::SampledTexture(registration) => {
                dispatch.set_sampled_texture(self.binding, registration.texture())
            }
            SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => {
                dispatch.set_storage_buffer(self.binding, buffer)
            }
        }
    }
}

/// The resource a surface id resolved to for one kernel binding, carried as
/// the kind the shader declares it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone)]
pub enum SurfaceBoundKernelBindingResource {
    /// A texture written through `imageStore`, and the layout it is tracked in.
    StorageImage(TextureRegistration),
    /// A texture read through a combined sampler, and the layout it is tracked in.
    SampledTexture(TextureRegistration),
    /// A tensor storage buffer, read and written as an SSBO.
    StorageBuffer(crate::core::rhi::Buffer),
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl SurfaceBoundKernelBindingResource {
    /// The layout a storage image's descriptor requires.
    pub const STORAGE_IMAGE_REQUIRED_LAYOUT: VulkanLayout = VulkanLayout::GENERAL;
    /// The layout a combined image sampler's descriptor requires.
    pub const SAMPLED_TEXTURE_REQUIRED_LAYOUT: VulkanLayout =
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL;

    /// The binding kind this resource is bound as.
    pub fn kind(&self) -> crate::core::rhi::SurfaceBoundKernelBindingKind {
        use crate::core::rhi::SurfaceBoundKernelBindingKind;
        match self {
            Self::StorageImage(_) => SurfaceBoundKernelBindingKind::StorageImage,
            Self::SampledTexture(_) => SurfaceBoundKernelBindingKind::SampledTexture,
            Self::StorageBuffer(_) => SurfaceBoundKernelBindingKind::StorageBuffer,
        }
    }

    /// The bound texture and the image layout its descriptor requires, or
    /// `None` for a storage buffer, which has no layout.
    pub fn texture_and_required_layout(&self) -> Option<(&TextureRegistration, VulkanLayout)> {
        match self {
            Self::StorageImage(registration) => {
                Some((registration, Self::STORAGE_IMAGE_REQUIRED_LAYOUT))
            }
            Self::SampledTexture(registration) => {
                Some((registration, Self::SAMPLED_TEXTURE_REQUIRED_LAYOUT))
            }
            Self::StorageBuffer(_) => None,
        }
    }

    /// The image a texture binding names; `None` for a storage buffer, or a
    /// texture that carries no image.
    pub(crate) fn bound_image(&self) -> Option<vulkanalia::vk::Image> {
        self.texture_and_required_layout()
            .and_then(|(registration, _)| registration.texture().vulkan_inner().image())
    }

    /// The bound storage buffer, or `None` for a texture.
    pub fn storage_buffer(&self) -> Option<&crate::core::rhi::Buffer> {
        match self {
            Self::StorageBuffer(buffer) => Some(buffer),
            Self::StorageImage(_) | Self::SampledTexture(_) => None,
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl BatchedComputeKernelDispatchBinding {
    /// This binding's access, its resource declared in `bound`'s table by
    /// the registration or buffer it names: a texture sampled at every level
    /// of every layer, level 0 of a storage image, or a storage buffer, each
    /// read and written by the compute shader.
    fn declared_in(
        &self,
        bound: &mut super::pass_lowering::PassListBoundForOneSubmission,
    ) -> super::pass_declaration::ResourceAccess {
        use super::pass_declaration::{
            AccessUsage, PassStages, ResourceAccess, StorageAccess, SubresourceRange,
        };
        use super::pass_lowering::BoundResource;
        use crate::vulkan::rhi::VulkanBufferLike as _;
        // A volume is one array layer however deep, its slices its depth.
        let every_layer_of =
            |registration: &TextureRegistration| registration.texture().shape().array_layer_count();
        let (resource, usage, subresources) = match &self.surface_bound_resource {
            SurfaceBoundKernelBindingResource::SampledTexture(registration) => (
                bound.resource_of_the_surface(
                    &registration_key(registration),
                    BoundResource::Texture(registration.clone()),
                ),
                AccessUsage::SampledRead {
                    binding: self.binding,
                    element: 0,
                },
                SubresourceRange {
                    mip_levels: 0..registration.texture().mip_level_count(),
                    array_layers: 0..every_layer_of(registration),
                },
            ),
            SurfaceBoundKernelBindingResource::StorageImage(registration) => (
                bound.resource_of_the_surface(
                    &registration_key(registration),
                    BoundResource::Texture(registration.clone()),
                ),
                AccessUsage::StorageImage {
                    binding: self.binding,
                    access: StorageAccess::ReadWrite,
                },
                SubresourceRange {
                    mip_levels: 0..1,
                    array_layers: 0..every_layer_of(registration),
                },
            ),
            SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => (
                bound.resource_of_the_surface(
                    &format!("storage buffer {:?}", buffer.vk_buffer()),
                    BoundResource::StorageBuffer(buffer.clone()),
                ),
                AccessUsage::StorageBuffer {
                    binding: self.binding,
                    access: StorageAccess::ReadWrite,
                },
                SubresourceRange::FIRST_LEVEL_OF_THE_FIRST_LAYER,
            ),
        };
        ResourceAccess::of(resource, usage, PassStages::COMPUTE_SHADER)
            .of_subresources(subresources)
    }
}

/// The key a pass list's table binds `registration` under: the registration
/// itself, so each layout cell over one image is a resource of its own and
/// learns the layout the recording leaves the image in.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn registration_key(registration: &TextureRegistration) -> String {
    format!(
        "texture registration {:p}",
        std::ptr::from_ref(registration.host_inner())
    )
}

impl GpuContext {
    /// Run every dispatch in `batch` as one pass list, recorded into one
    /// command buffer and submitted once, and return when that submission has
    /// completed, so a caller leaving this call has its writes visible, exactly
    /// as after a single dispatch.
    ///
    /// The cost this exists to avoid is per-dispatch: N dispatches recorded
    /// separately cost N submissions and N waits — the single-dispatch
    /// escalate op runs as a batch of one through this very method. Batched,
    /// N passes cost one submission and one wait.
    ///
    /// Each dispatch is a compute pass of the list, recorded by the one
    /// recorder every pass list is recorded by, through a descriptor set of
    /// its kernel no running submission uses and no earlier pass of the list
    /// took, picked under the lock every pass list submits under. A kernel
    /// runs in at most as many dispatches of one batch as it holds sets; one
    /// past that is refused, naming the dispatch. Each written texture's
    /// completion timeline is signaled as a graphics batch signals it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tracing::instrument(level = "trace", skip_all, fields(dispatches = batch.len()))]
    pub fn dispatch_compute_kernel_batch(
        &self,
        batch: &[BatchedComputeKernelDispatch],
    ) -> Result<()> {
        self.dispatch_compute_kernel_batch_answering_its_submission(batch)?
            .waited_for_its_completion
    }

    /// [`Self::dispatch_compute_kernel_batch`], answering the submission the
    /// queue accepted apart from how the wait for it went: `Err` only for a
    /// batch refused before anything was submitted, and an accepted
    /// submission whose wait failed answered with that failure inside, so a
    /// caller still learns the layouts and completion values the submission
    /// leaves behind.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tracing::instrument(level = "trace", skip_all, fields(dispatches = batch.len()))]
    pub(crate) fn dispatch_compute_kernel_batch_answering_its_submission(
        &self,
        batch: &[BatchedComputeKernelDispatch],
    ) -> Result<ComputeBatchSubmitted> {
        use super::pass_declaration::{
            ComputePass, DeclaredKernel, KernelInterface, PassDeclaration, PassKind,
        };
        use super::pass_lowering::{BoundKernel, PassListBoundForOneSubmission};

        if batch.is_empty() {
            return Ok(ComputeBatchSubmitted {
                completions: CompletionsAComputeBatchSignaled::default(),
                waited_for_its_completion: Ok(()),
            });
        }
        let mut bound = PassListBoundForOneSubmission::default();
        for (index, dispatch) in batch.iter().enumerate() {
            // A batch's only dispatch is named by nothing, so its refusals
            // name no dispatch of a batch its caller never wrote.
            let name = if batch.len() == 1 {
                String::new()
            } else {
                format!("dispatch {index} of this batch")
            };
            let kernel_id = format!("compute kernel {:#x}", dispatch.kernel.handle as usize);
            bound.bind_the_kernel(&kernel_id, || {
                BoundKernel::Compute(Arc::clone(&dispatch.kernel))
            });
            let accesses = dispatch
                .bindings
                .iter()
                .map(|binding| binding.declared_in(&mut bound))
                .collect();
            bound.push(PassDeclaration {
                name,
                kind: PassKind::Compute(ComputePass {
                    kernel: DeclaredKernel {
                        kernel_id,
                        interface: Arc::new(KernelInterface::of_compute_kernel_bindings(
                            dispatch.kernel.host_inner().bindings(),
                        )),
                    },
                    group_count: [
                        dispatch.group_count_x,
                        dispatch.group_count_y,
                        dispatch.group_count_z,
                    ],
                    push_constants: dispatch.push_constants.clone(),
                    uniform_buffers: Vec::new(),
                }),
                accesses,
            })?;
        }
        let passes = self.lower_the_pass_list(&bound)?;
        let in_flight = self.submit_the_lowered_passes(&passes)?;
        in_flight.hold_until_its_submission_completes(Box::new(WhatAComputeBatchReads {
            passes,
            bound,
        }));
        let completions_signaled = in_flight.completions_signaled();
        let waited_for_its_completion = self.wait_for_the_pass_list(in_flight).map(drop);
        tracing::debug!(
            rhi_op = "dispatch_compute_kernel_batch",
            dispatches = batch.len(),
            waited = waited_for_its_completion.is_ok(),
            "GpuContext::dispatch_compute_kernel_batch — one submission, one wait"
        );
        Ok(ComputeBatchSubmitted {
            completions: CompletionsAComputeBatchSignaled {
                completions_signaled,
            },
            waited_for_its_completion,
        })
    }

    /// How many batches running a compute pass this context has submitted.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn compute_batches_submitted(&self) -> usize {
        self.compute_batches_submitted
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Hold every later batch running a compute pass back on the GPU until
    /// `timeline` reaches `value`: each is submitted as any batch is, and runs
    /// once the test signals the timeline.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn hold_every_compute_batch_back_until(
        &self,
        timeline: std::sync::Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        value: u64,
    ) {
        *self.compute_batches_held_back_until.lock() =
            Some(super::BatchHeldBackUntil { timeline, value });
    }
}

/// A batch of compute dispatches the queue accepted, and how the wait for its
/// submission went.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) struct ComputeBatchSubmitted {
    /// The value the submission signals on each written texture's completion
    /// timeline.
    pub(crate) completions: CompletionsAComputeBatchSignaled,
    /// `Err` when the wait for the submission failed or ran out: the
    /// submission still runs, and leaves each texture it binds in the layout
    /// its recording left it in.
    pub(crate) waited_for_its_completion: Result<()>,
}

/// The value a batch of compute dispatches signals on each written texture's
/// completion timeline.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Default)]
pub(crate) struct CompletionsAComputeBatchSignaled {
    completions_signaled: Vec<
        crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionSignaled,
    >,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl CompletionsAComputeBatchSignaled {
    /// The value the batch signaled on `registration`'s completion timeline;
    /// `None` for a texture it did not write, or one with no completion
    /// timeline.
    pub(crate) fn completion_value_signaled_for(
        &self,
        registration: &TextureRegistration,
    ) -> Option<u64> {
        super::graphics_batches_in_flight::completion_value_among(
            &self.completions_signaled,
            registration,
        )
    }
}

/// Everything a batch of compute dispatches reads on the GPU, held until its
/// submission completes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(
    dead_code,
    reason = "held only so its textures and buffers outlive the GPU's reads of them"
)]
struct WhatAComputeBatchReads {
    passes: Vec<super::pass_lowering::LoweredPassNamed>,
    bound: super::pass_lowering::PassListBoundForOneSubmission,
}
