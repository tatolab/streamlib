// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;

/// One dispatch inside a batched recording, with its bindings already resolved
/// to registrations.
///
/// Resolution happens before the recording opens, on purpose: a name the shader
/// does not declare, or a surface this graph cannot resolve, is a caller
/// mistake, and refusing it while a command buffer is open would mean unwinding
/// one.
/// Owned rather than borrowing: a kernel and a registration are both opaque
/// `Arc` handles whose clone is a refcount bump, and a cloned registration
/// shares the very state `note_the_access_a_write_left` writes — so owning them costs a
/// few increments and spares the caller a second set of vectors to borrow from.
pub struct BatchedComputeKernelDispatch {
    /// What its time on the GPU is shown by, and what a refusal calls it; where `None`, its place
    /// in the batch.
    pub name: Option<String>,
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
pub struct BatchedComputeKernelDispatchBinding {
    /// Descriptor binding number the kernel declares this resource at.
    pub binding: u32,
    /// The surface bound there, as the kind the shader declares it.
    pub surface_bound_resource: SurfaceBoundKernelBindingResource,
}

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
            SurfaceBoundKernelBindingResource::AccelerationStructure(top_level) => {
                dispatch.set_acceleration_structure(self.binding, top_level)
            }
        }
    }
}

/// The resource a surface or acceleration structure id resolved to for one kernel binding, carried as
/// the kind the shader declares it.
#[derive(Clone)]
pub enum SurfaceBoundKernelBindingResource {
    /// A texture written through `imageStore`, and the layout it is tracked in.
    StorageImage(TextureRegistration),
    /// A texture read through a combined sampler, and the layout it is tracked in.
    SampledTexture(TextureRegistration),
    /// A tensor storage buffer, read and written as an SSBO.
    StorageBuffer(crate::core::rhi::Buffer),
    /// A top-level acceleration structure the shader traces rays through.
    AccelerationStructure(crate::vulkan::rhi::VulkanAccelerationStructure),
}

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
            Self::AccelerationStructure(_) => SurfaceBoundKernelBindingKind::AccelerationStructure,
        }
    }

    /// The completion timeline the bound surface carries, if any.
    pub(crate) fn completion_timeline(&self) -> Option<&Arc<SurfaceCompletionTimeline>> {
        match self {
            Self::StorageImage(registration) | Self::SampledTexture(registration) => {
                registration.completion_timeline()
            }
            Self::StorageBuffer(buffer) => buffer.completion_timeline(),
            Self::AccelerationStructure(_) => None,
        }
    }

    /// The bound texture and the image layout its descriptor requires, or
    /// `None` for a storage buffer or an acceleration structure, which have no
    /// layout.
    pub fn texture_and_required_layout(&self) -> Option<(&TextureRegistration, VulkanLayout)> {
        match self {
            Self::StorageImage(registration) => {
                Some((registration, Self::STORAGE_IMAGE_REQUIRED_LAYOUT))
            }
            Self::SampledTexture(registration) => {
                Some((registration, Self::SAMPLED_TEXTURE_REQUIRED_LAYOUT))
            }
            Self::StorageBuffer(_) | Self::AccelerationStructure(_) => None,
        }
    }

    /// The image a texture binding names; `None` for any other resource, or a
    /// texture that carries no image.
    pub(crate) fn bound_image(&self) -> Option<vulkanalia::vk::Image> {
        self.texture_and_required_layout()
            .and_then(|(registration, _)| registration.texture().vulkan_inner().image())
    }

    /// The bound storage buffer, or `None` for any other resource.
    pub fn storage_buffer(&self) -> Option<&crate::core::rhi::Buffer> {
        match self {
            Self::StorageBuffer(buffer) => Some(buffer),
            Self::StorageImage(_) | Self::SampledTexture(_) | Self::AccelerationStructure(_) => {
                None
            }
        }
    }
}

impl BatchedComputeKernelDispatchBinding {
    /// This binding's access, its resource declared in `bound`'s table by
    /// the registration or buffer it names: a texture sampled at every level
    /// of every layer, or level 0 of a storage image, read and written by the
    /// compute shader, or a storage buffer, written too unless one of
    /// `bindings_of_the_kernel` says the shader only reads it. An acceleration
    /// structure is traced through rather than accessed.
    fn declared_in(
        &self,
        bound: &mut super::pass_lowering::PassListBoundForOneSubmission,
        bindings_of_the_kernel: &[crate::core::rhi::ComputeBindingSpec],
    ) -> DeclaredBindingOfADispatch {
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
                    access: StorageAccess::read_unless_written(
                        bindings_of_the_kernel
                            .iter()
                            .find(|declared| declared.binding == self.binding)
                            .is_none_or(|declared| declared.written_by_the_shader()),
                    ),
                },
                SubresourceRange::FIRST_LEVEL_OF_THE_FIRST_LAYER,
            ),
            SurfaceBoundKernelBindingResource::AccelerationStructure(top_level) => {
                return DeclaredBindingOfADispatch::Traced(
                    bound.trace_through_the_acceleration_structure(self.binding, top_level.clone()),
                );
            }
        };
        DeclaredBindingOfADispatch::Accessed(
            ResourceAccess::of(resource, usage, PassStages::COMPUTE_SHADER)
                .of_subresources(subresources),
        )
    }
}

/// How a compute pass declares one binding of a dispatch.
enum DeclaredBindingOfADispatch {
    Accessed(super::pass_declaration::ResourceAccess),
    Traced(super::pass_declaration::AccelerationStructureTraced),
}

/// The key a pass list's table binds `registration` under: the registration
/// itself, so each layout cell over one image is a resource of its own and
/// learns the layout the recording leaves the image in.
fn registration_key(registration: &TextureRegistration) -> String {
    format!(
        "texture registration {:p}",
        std::ptr::from_ref(registration.host_inner())
    )
}

impl super::pass_lowering::PassListBoundForOneSubmission {
    /// The pass list `batch` runs as: a compute pass for each dispatch, in order, every resource it
    /// binds declared by the registration or buffer it names.
    pub(crate) fn of_a_compute_batch(batch: &[BatchedComputeKernelDispatch]) -> Result<Self> {
        use super::pass_declaration::{
            ComputePass, DeclaredKernel, KernelInterface, PassDeclaration, PassKind,
        };
        use super::pass_lowering::BoundKernel;

        let mut bound = Self::default();
        for (index, dispatch) in batch.iter().enumerate() {
            // A batch's only dispatch is named by nothing, so its refusals
            // name no dispatch of a batch its caller never wrote.
            let name = match &dispatch.name {
                Some(name) => name.clone(),
                None if batch.len() == 1 => String::new(),
                None => format!("dispatch {index} of this batch"),
            };
            let bindings_of_the_kernel = dispatch.kernel.host_inner().bindings();
            let kernel_id = bound.bind_the_kernel(
                "a batched compute kernel",
                BoundKernel::Compute(Arc::clone(&dispatch.kernel)),
            );
            let mut accesses = Vec::with_capacity(dispatch.bindings.len());
            let mut acceleration_structures = Vec::new();
            for binding in &dispatch.bindings {
                match binding.declared_in(&mut bound, bindings_of_the_kernel) {
                    DeclaredBindingOfADispatch::Accessed(access) => accesses.push(access),
                    DeclaredBindingOfADispatch::Traced(traced) => {
                        acceleration_structures.push(traced)
                    }
                }
            }
            bound.push(PassDeclaration {
                name,
                kind: PassKind::Compute(ComputePass {
                    kernel: DeclaredKernel {
                        kernel_id,
                        interface: Arc::new(KernelInterface::of_compute_kernel_bindings(
                            bindings_of_the_kernel,
                        )),
                    },
                    group_count: [
                        dispatch.group_count_x,
                        dispatch.group_count_y,
                        dispatch.group_count_z,
                    ],
                    push_constants: dispatch.push_constants.clone(),
                    uniform_buffers: Vec::new(),
                    acceleration_structures,
                }),
                accesses,
            })?;
        }
        Ok(bound)
    }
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
    #[tracing::instrument(level = "trace", skip_all, fields(dispatches = batch.len()))]
    pub fn dispatch_compute_kernel_batch(
        &self,
        batch: &[BatchedComputeKernelDispatch],
    ) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let bound = super::pass_lowering::PassListBoundForOneSubmission::of_a_compute_batch(batch)?;
        let passes = self.lower_the_pass_list(&bound)?;
        let in_flight = self.submit_the_lowered_passes(&passes, None)?;
        in_flight.hold_until_its_submission_completes(Box::new(WhatAComputeBatchReads {
            passes,
            bound,
        }));
        self.wait_for_the_pass_list(in_flight)?;
        tracing::debug!(
            rhi_op = "dispatch_compute_kernel_batch",
            dispatches = batch.len(),
            "GpuContext::dispatch_compute_kernel_batch — one submission, one wait"
        );
        Ok(())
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
    #[cfg(test)]
    pub(crate) fn hold_every_compute_batch_back_until(
        &self,
        timeline: std::sync::Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        value: u64,
    ) {
        *self.compute_batches_held_back_until.lock() =
            Some(super::BatchHeldBackUntil { timeline, value });
    }
}

/// Everything a batch of compute dispatches reads on the GPU, held until its
/// submission completes.
#[allow(
    dead_code,
    reason = "held only so its textures and buffers outlive the GPU's reads of them"
)]
struct WhatAComputeBatchReads {
    passes: Vec<super::pass_lowering::LoweredPassNamed>,
    bound: super::pass_lowering::PassListBoundForOneSubmission,
}
