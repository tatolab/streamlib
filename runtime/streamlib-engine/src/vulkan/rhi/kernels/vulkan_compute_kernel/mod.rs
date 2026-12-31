// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Vulkan compute-kernel RHI: shader pipeline, descriptor sets and dispatch slots.
//!
//! Pattern (Granite-style): the kernel author declares the binding layout once
//! as data; the RHI reflects the SPIR-V at creation, validates the declaration
//! against the shader, and from that point on the user calls typed setters by
//! slot. `dispatch()` flushes pending descriptor writes into one of the
//! kernel's dispatch slots, records that slot's command buffer, submits, and
//! waits.
//!
//! Binding kinds supported today: storage buffer, uniform buffer, sampled
//! texture (with a default linear-clamp sampler), storage image, top-level
//! acceleration structure. All bindings live on descriptor set 0.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{
    BufferUsages, ComputeBindingKind, ComputeBindingSpec, ComputeKernelDescriptor, Texture,
};
use crate::core::{Error, Result};

use crate::vulkan::rhi::{
    AccelerationStructureKind, HostVulkanDevice, HostVulkanQueueSubmissionsUsingAResource,
    SampledImageReadLayout, VulkanAccelerationStructure, VulkanBufferLike,
};

/// Rich data backing a [`VulkanComputeKernel`], reached through the
/// kernel's opaque handle: shader pipeline, descriptor sets and the dispatch
/// slots.
///
/// Each dispatch flushes its staged descriptor writes into a free dispatch
/// slot, records that slot's command buffer, submits, and waits. Dispatches
/// staged through [`VulkanComputeKernel::begin_dispatch`] on different
/// threads take different slots, so they overlap on the GPU.
pub(crate) struct VulkanComputeKernelInner {
    label: String,
    vulkan_device: Arc<HostVulkanDevice>,
    device: vulkanalia::Device,
    queue: vk::Queue,
    bindings: Vec<ComputeBindingSpec>,
    push_constant_size: u32,
    /// The pipeline, its layouts, shader module and samplers, shared with
    /// every kernel built over it with descriptor sets of its own.
    shared_pipeline: Arc<KernelPipelineSharedByItsDescriptorRings>,
    /// How it counts the rays it traces; `None` for a kernel that traces none.
    counting_rays: Option<Arc<pipeline_counting_rays::PipelineCountingRaysOnceBuilt>>,
    /// The pool this kernel's descriptor sets are allocated from, its own.
    descriptor_pool: vk::DescriptorPool,
    /// The descriptor set [`Self::record`] writes, apart from every dispatch
    /// slot's.
    record_descriptor_set: vk::DescriptorSet,
    /// The descriptor sets a batched recording writes, one per dispatch of
    /// this kernel a batch may still have in flight; the batch picks a set
    /// whose last submission has retired.
    batch_descriptor_sets: [vk::DescriptorSet; COMPUTE_BATCH_DESCRIPTOR_SETS],
    /// What one in-flight dispatch owns; a dispatch takes the next free one.
    dispatch_slots: Vec<Mutex<ComputeDispatchSlot>>,
    /// The slot the next dispatch tries first.
    next_dispatch_slot: AtomicUsize,
    /// Binding indices that were declared with `pImmutableSamplers` at
    /// descriptor-set-layout creation time. Callers binding such a slot
    /// must use [`Self::set_combined_image_sampler_view`] (view-only) —
    /// the immutable sampler is baked into the layout and any sampler in
    /// the descriptor write is ignored. Empty when the kernel was built
    /// via [`Self::new`].
    immutable_sampler_bindings: Vec<u32>,
    pending: Mutex<PendingState>,
    /// Every submission that recorded this kernel's pipeline or descriptor
    /// sets: its own dispatches', and those of each command recorder that
    /// recorded it. Its drop waits for these alone, and lets go of the shared
    /// pipeline only then.
    submissions_using_it: HostVulkanQueueSubmissionsUsingAResource,
}

/// How many dispatches one kernel can have in flight at once: the engine's two
/// frames in flight.
const COMPUTE_DISPATCH_SLOTS: usize = 2;

/// How many batched recordings of one kernel can be in flight at once.
pub(crate) const COMPUTE_BATCH_DESCRIPTOR_SETS: usize = 2;

/// The sets a kernel records into a caller's command buffer through: one for
/// `record`, then the batch descriptor sets.
const RECORDING_DESCRIPTOR_SETS: usize = 1 + COMPUTE_BATCH_DESCRIPTOR_SETS;

/// The Vulkan state one dispatch records, submits and waits on. Each slot has
/// its own command pool, because a pool may record on one thread at a time.
struct ComputeDispatchSlot {
    descriptor_set: vk::DescriptorSet,
    command_pool: vk::CommandPool,
    command_buffer: vk::CommandBuffer,
    fence: vk::Fence,
}

#[derive(Default)]
struct PendingState {
    bindings: HashMap<u32, BindingResource>,
    push_constants: Vec<u8>,
}

#[derive(Clone, Copy)]
enum BindingResource {
    Buffer {
        buffer: vk::Buffer,
        offset: vk::DeviceSize,
        range: vk::DeviceSize,
    },
    /// `COMBINED_IMAGE_SAMPLER` write — `sampler` may be `VK_NULL_HANDLE`
    /// when the descriptor-set layout slot uses an immutable sampler
    /// (per `pImmutableSamplers` at layout-creation time; the sampler
    /// field in the write is then ignored by the implementation).
    SampledImage {
        view: vk::ImageView,
        sampler: vk::Sampler,
    },
    /// `SAMPLED_IMAGE` write — image view only, no sampler. GLSL
    /// `texture2D` / `texelFetch` style.
    SampledImageOnly {
        view: vk::ImageView,
        layout: SampledImageReadLayout,
    },
    StorageImage {
        view: vk::ImageView,
    },
    /// `ACCELERATION_STRUCTURE_KHR` write. Whoever records the dispatch keeps
    /// the structure alive until its submission completes, as it does every
    /// buffer and image here.
    AccelerationStructure {
        handle: vk::AccelerationStructureKHR,
    },
}

mod descriptor_sets_of_its_own;
mod dispatch_and_recording;
mod kernel_construction;
mod one_dispatch;
mod pipeline_counting_rays;
mod pipeline_creation;
mod spirv_validation;

use crate::vulkan::rhi::kernels::kernel_pipeline_shared_by_its_descriptor_rings::KernelPipelineSharedByItsDescriptorRings;
pub use one_dispatch::ComputeKernelDispatch;
pub(crate) use pipeline_counting_rays::{
    PassCountingItsRays, create_the_set_layout_of_a_ray_count,
};
use pipeline_creation::{vk_image_view_for, vk_image_view_of_level_for};

impl VulkanComputeKernelInner {
    /// Bind the part of a storage buffer from `byte_offset` to its end at
    /// `binding`, so the shader's byte 0 is the buffer's `byte_offset`.
    /// Refused unless `byte_offset` is a multiple of the device's
    /// `minStorageBufferOffsetAlignment` and inside the buffer.
    fn stage_storage_buffer_from_byte_offset(
        &self,
        staged: &mut PendingState,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
        byte_offset: vk::DeviceSize,
    ) -> Result<()> {
        self.expect_kind(binding, ComputeBindingKind::StorageBuffer)?;
        let (vk_buffer, buffer_size) = buffer.vk_buffer_bound_as(BufferUsages::STORAGE, || {
            format!("Compute kernel '{}' binding {binding}", self.label)
        })?;
        let alignment = self.vulkan_device.min_storage_buffer_offset_alignment();
        if alignment != 0 && !byte_offset.is_multiple_of(alignment) {
            return Err(Error::Configuration(format!(
                "Compute kernel '{}': storage-buffer offset {byte_offset} at binding {binding} is \
                 not a multiple of the device's minStorageBufferOffsetAlignment {alignment}",
                self.label
            )));
        }
        if byte_offset >= buffer_size {
            return Err(Error::Configuration(format!(
                "Compute kernel '{}': storage-buffer offset {byte_offset} at binding {binding} is \
                 past the end of the {buffer_size}-byte buffer",
                self.label
            )));
        }
        staged.bindings.insert(
            binding,
            BindingResource::Buffer {
                buffer: vk_buffer,
                offset: byte_offset,
                range: buffer_size - byte_offset,
            },
        );
        Ok(())
    }

    /// Bind a uniform buffer at `binding`. The slot must be declared as
    /// [`ComputeBindingKind::UniformBuffer`] in the descriptor, and the
    /// buffer created with [`BufferUsages::UNIFORM`].
    fn stage_uniform_buffer(
        &self,
        staged: &mut PendingState,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.expect_kind(binding, ComputeBindingKind::UniformBuffer)?;
        let (vk_buffer, buffer_size) = buffer.vk_buffer_bound_as(BufferUsages::UNIFORM, || {
            format!("Compute kernel '{}' binding {binding}", self.label)
        })?;
        staged.bindings.insert(
            binding,
            BindingResource::Buffer {
                buffer: vk_buffer,
                offset: 0,
                range: buffer_size,
            },
        );
        Ok(())
    }

    /// Bind a sampled texture at `binding`, read through the binding's
    /// sampler. Errors if the binding was given an immutable sampler at
    /// construction, which Vulkan reads in place of any sampler written here;
    /// bind that slot with [`Self::set_combined_image_sampler_view`].
    fn stage_sampled_texture(
        &self,
        staged: &mut PendingState,
        binding: u32,
        texture: &Texture,
    ) -> Result<()> {
        self.expect_kind(binding, ComputeBindingKind::SampledTexture)?;
        if self.immutable_sampler_bindings.contains(&binding) {
            return Err(Error::GpuError(format!(
                "Compute kernel '{}': binding {} has an immutable sampler from \
                 the descriptor-set layout (`new_with_immutable_samplers`); \
                 use set_combined_image_sampler_view instead — Vulkan reads the \
                 immutable sampler in place of any sampler set_sampled_texture \
                 would write",
                self.label, binding,
            )));
        }
        let view = vk_image_view_for(texture)?;
        let declared = self
            .bindings
            .iter()
            .find(|spec| spec.binding == binding)
            .and_then(|spec| spec.sampler);
        let sampler = self.shared_pipeline.samplers.sampler_for(declared)?;
        staged
            .bindings
            .insert(binding, BindingResource::SampledImage { view, sampler });
        Ok(())
    }

    /// Bind a storage image at `binding`: level 0 of `texture`. Caller is
    /// responsible for ensuring the texture's `STORAGE_BINDING` usage was set
    /// when it was created.
    fn stage_storage_image(
        &self,
        staged: &mut PendingState,
        binding: u32,
        texture: &Texture,
    ) -> Result<()> {
        self.stage_storage_image_of_level(staged, binding, texture, 0)
    }

    /// Bind mip level `mip_level` of `texture` as the storage image at
    /// `binding`, through a view of that level alone. The texture's levels
    /// share one layout, GENERAL at dispatch time.
    fn stage_storage_image_of_level(
        &self,
        staged: &mut PendingState,
        binding: u32,
        texture: &Texture,
        mip_level: u32,
    ) -> Result<()> {
        self.expect_kind(binding, ComputeBindingKind::StorageImage)?;
        let view = vk_image_view_of_level_for(texture, mip_level)?;
        staged
            .bindings
            .insert(binding, BindingResource::StorageImage { view });
        Ok(())
    }

    /// Bind a raw `vk::ImageView` to a [`ComputeBindingKind::SampledImage`]
    /// slot (Vulkan `VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE` — GLSL `texture2D`).
    ///
    /// Escape hatch for callers that build per-plane reinterpreted-format
    /// views by hand against a
    /// multi-planar image — those views can't be expressed through the
    /// higher-level [`Self::stage_sampled_texture`] / [`Self::stage_storage_image`]
    /// setters that take engine `Texture` handles. `layout` is the layout the
    /// view is in at dispatch time, written into the descriptor.
    fn stage_sampled_image_view(
        &self,
        staged: &mut PendingState,
        binding: u32,
        view: vk::ImageView,
        layout: SampledImageReadLayout,
    ) -> Result<()> {
        self.expect_kind(binding, ComputeBindingKind::SampledImage)?;
        staged
            .bindings
            .insert(binding, BindingResource::SampledImageOnly { view, layout });
        Ok(())
    }

    /// Bind a raw `vk::ImageView` to a [`ComputeBindingKind::StorageImage`]
    /// slot. Escape hatch for callers that build per-plane reinterpreted-
    /// format storage views by hand against a multi-planar image. The
    /// view must be in `GENERAL` layout at dispatch time.
    fn stage_storage_image_view(
        &self,
        staged: &mut PendingState,
        binding: u32,
        view: vk::ImageView,
    ) -> Result<()> {
        self.expect_kind(binding, ComputeBindingKind::StorageImage)?;
        staged
            .bindings
            .insert(binding, BindingResource::StorageImage { view });
        Ok(())
    }

    /// Bind a top-level acceleration structure at `binding`, for the shader's
    /// inline ray queries to trace through.
    fn stage_acceleration_structure(
        &self,
        staged: &mut PendingState,
        binding: u32,
        top_level: &VulkanAccelerationStructure,
    ) -> Result<()> {
        self.expect_kind(binding, ComputeBindingKind::AccelerationStructure)?;
        if top_level.kind() != AccelerationStructureKind::TopLevel {
            return Err(Error::GpuError(format!(
                "Compute kernel '{}': binding {binding} expects a top-level acceleration \
                 structure, got {:?}",
                self.label,
                top_level.kind()
            )));
        }
        staged.bindings.insert(
            binding,
            BindingResource::AccelerationStructure {
                handle: top_level.vk_handle(),
            },
        );
        Ok(())
    }

    /// Stage push constants for the next dispatch. Size must match the kernel's
    /// declared `push_constant_size` (and be 4-byte aligned per Vulkan).
    fn stage_push_constants(&self, staged: &mut PendingState, bytes: &[u8]) -> Result<()> {
        if bytes.len() as u32 != self.push_constant_size {
            return Err(Error::GpuError(format!(
                "Compute kernel '{}': push-constant size mismatch — got {} bytes, kernel declares {}",
                self.label,
                bytes.len(),
                self.push_constant_size
            )));
        }
        staged.push_constants = bytes.to_vec();
        Ok(())
    }

    /// Convenience: stage a `Copy` value as push constants by reinterpreting its
    /// bytes. The value's size in bytes must match `push_constant_size`.
    fn stage_push_constants_value<T: Copy>(
        &self,
        staged: &mut PendingState,
        value: &T,
    ) -> Result<()> {
        let size = std::mem::size_of::<T>();
        let bytes = unsafe { std::slice::from_raw_parts(value as *const T as *const u8, size) };
        self.stage_push_constants(staged, bytes)
    }

    /// Bindings declared at construction time, in declaration order.
    pub(crate) fn bindings(&self) -> &[ComputeBindingSpec] {
        &self.bindings
    }

    /// Push-constant size in bytes (0 if the kernel has none).
    pub(crate) fn push_constant_size(&self) -> u32 {
        self.push_constant_size
    }

    /// Every submission that recorded this kernel, which a command recorder
    /// recording it notes its own submission on.
    pub(crate) fn submissions_using_it(&self) -> &HostVulkanQueueSubmissionsUsingAResource {
        &self.submissions_using_it
    }

    fn expect_kind(&self, binding: u32, expected: ComputeBindingKind) -> Result<()> {
        let spec = self
            .bindings
            .iter()
            .find(|b| b.binding == binding)
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "Compute kernel '{}': binding {} not declared",
                    self.label, binding
                ))
            })?;
        if spec.kind != expected {
            return Err(Error::GpuError(format!(
                "Compute kernel '{}': binding {} declared as {:?}, but {:?} was set",
                self.label, binding, spec.kind, expected
            )));
        }
        Ok(())
    }
}

impl Drop for VulkanComputeKernelInner {
    fn drop(&mut self) {
        // Every dispatch slot is free, since a dispatch holds its slot, and so
        // the kernel, until its fence signals; the submissions that recorded the
        // kernel are all this waits for.
        let Ok(()) = self.submissions_using_it.wait_before_it_is_destroyed(
            &self.vulkan_device,
            format_args!("Compute kernel '{}'", self.label),
            (),
        ) else {
            // Work that may still read either pipeline is pending, so both are
            // leaked with this kernel's own objects.
            std::mem::forget(Arc::clone(&self.shared_pipeline));
            std::mem::forget(self.counting_rays.clone());
            return;
        };
        unsafe {
            for slot in self.dispatch_slots.drain(..) {
                let slot = slot.into_inner();
                self.device.destroy_fence(slot.fence, None);
                self.device.destroy_command_pool(slot.command_pool, None);
            }
            self.device
                .destroy_descriptor_pool(self.descriptor_pool, None);
        }
    }
}

// Each dispatch slot's handles are used only under that slot's `Mutex`, held
// from recording until its fence signals. The `Mutex` around `pending`
// serializes setter writes across threads.
unsafe impl Send for VulkanComputeKernelInner {}
unsafe impl Sync for VulkanComputeKernelInner {}

impl std::fmt::Debug for VulkanComputeKernelInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VulkanComputeKernelInner")
            .field("label", &self.label)
            .field("bindings", &self.bindings)
            .field("push_constant_size", &self.push_constant_size)
            .finish()
    }
}

// =============================================================================
// Public handle
// =============================================================================

/// Compute kernel — a layout-stable `#[repr(C)]` handle over an opaque
/// pointer to an `Arc<VulkanComputeKernelInner>`, plus cached POD
/// descriptors. `Clone` / `Drop` manage the inner Arc's strong count.
///
/// The `push_constant_size()` POD getter reads the cached field,
/// captured by [`Self::from_arc_into_raw`] at construction and never
/// mutated over the kernel's lifetime.
#[repr(C)]
pub struct VulkanComputeKernel {
    /// Opaque handle to the host's `Arc<VulkanComputeKernelInner>`.
    pub(crate) handle: *const c_void,
    /// Cached push-constant size in bytes. Set at construction; fixed
    /// for the kernel's lifetime.
    pub(crate) cached_push_constant_size: u32,
    /// Reserved padding so the struct stays 8-byte aligned and the
    /// trailing bytes of the last 4-byte field are deterministic.
    pub(crate) _reserved_padding: u32,
}

unsafe impl Send for VulkanComputeKernel {}
unsafe impl Sync for VulkanComputeKernel {}

impl VulkanComputeKernel {
    /// Create from a SPIR-V descriptor. Engine-side entry; mirrors
    /// `VulkanComputeKernelInner::new`.
    pub fn new(
        vulkan_device: &Arc<HostVulkanDevice>,
        descriptor: &ComputeKernelDescriptor<'_>,
    ) -> Result<Self> {
        let inner = VulkanComputeKernelInner::new(vulkan_device, descriptor)?;
        Ok(Self::from_arc_into_raw(Arc::new(inner)))
    }

    /// [`Self::new`], keeping the pipeline's on-disk cache in the project's
    /// `pipeline_cache_directory_of_its_project` when one is given.
    pub fn new_caching_its_pipeline_in(
        vulkan_device: &Arc<HostVulkanDevice>,
        descriptor: &ComputeKernelDescriptor<'_>,
        pipeline_cache_directory_of_its_project: Option<&Path>,
    ) -> Result<Self> {
        let inner = VulkanComputeKernelInner::new_caching_its_pipeline_in(
            vulkan_device,
            descriptor,
            pipeline_cache_directory_of_its_project,
        )?;
        Ok(Self::from_arc_into_raw(Arc::new(inner)))
    }

    /// Create from a SPIR-V descriptor and a list of immutable samplers
    /// to bake into the descriptor-set layout. Mirrors
    /// [`VulkanComputeKernelInner::new_with_immutable_samplers`].
    pub fn new_with_immutable_samplers(
        vulkan_device: &Arc<HostVulkanDevice>,
        descriptor: &ComputeKernelDescriptor<'_>,
        immutable_samplers: &[(u32, vk::Sampler)],
    ) -> Result<Self> {
        let inner = VulkanComputeKernelInner::new_with_immutable_samplers(
            vulkan_device,
            descriptor,
            immutable_samplers,
        )?;
        Ok(Self::from_arc_into_raw(Arc::new(inner)))
    }

    pub(crate) fn from_arc_into_raw(arc: Arc<VulkanComputeKernelInner>) -> Self {
        let cached_push_constant_size = arc.push_constant_size();
        let handle = Arc::into_raw(arc) as *const c_void;
        Self {
            handle,
            cached_push_constant_size,
            _reserved_padding: 0,
        }
    }

    pub(crate) fn host_inner(&self) -> &VulkanComputeKernelInner {
        unsafe { &*(self.handle as *const VulkanComputeKernelInner) }
    }

    /// Stage one binding or the push constants into the kernel's own staging,
    /// which the next [`Self::dispatch`] or `record` takes.
    fn stage_on_the_kernel<R>(
        &self,
        stage: impl FnOnce(&VulkanComputeKernelInner, &mut PendingState) -> R,
    ) -> R {
        let kernel = self.host_inner();
        stage(kernel, &mut kernel.pending.lock())
    }

    /// Bind a storage buffer (SSBO) at `binding`: a
    /// [`crate::core::rhi::Buffer`] created with [`BufferUsages::STORAGE`], or
    /// a [`crate::core::rhi::PixelBuffer`], whose allocations carry it from
    /// birth.
    pub fn set_storage_buffer(
        &self,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| {
            kernel.stage_storage_buffer_from_byte_offset(staged, binding, buffer, 0)
        })
    }

    /// Bind a storage buffer from `byte_offset` to its end at `binding`. See
    /// [`VulkanComputeKernelInner::stage_storage_buffer_from_byte_offset`].
    pub(crate) fn set_storage_buffer_from_byte_offset(
        &self,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
        byte_offset: u64,
    ) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| {
            kernel.stage_storage_buffer_from_byte_offset(staged, binding, buffer, byte_offset)
        })
    }

    /// Bind a uniform buffer (UBO) at `binding`: a
    /// [`crate::core::rhi::Buffer`] created with [`BufferUsages::UNIFORM`].
    pub fn set_uniform_buffer(
        &self,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| {
            kernel.stage_uniform_buffer(staged, binding, buffer)
        })
    }

    pub fn set_sampled_texture(&self, binding: u32, texture: &Texture) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| {
            kernel.stage_sampled_texture(staged, binding, texture)
        })
    }

    pub fn set_storage_image(&self, binding: u32, texture: &Texture) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| {
            kernel.stage_storage_image(staged, binding, texture)
        })
    }

    /// Bind mip level `mip_level` of `texture` as the storage image at
    /// `binding`, so the dispatch writes that level. See
    /// [`VulkanComputeKernelInner::stage_storage_image_of_level`].
    pub fn set_storage_image_of_level(
        &self,
        binding: u32,
        texture: &Texture,
        mip_level: u32,
    ) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| {
            kernel.stage_storage_image_of_level(staged, binding, texture, mip_level)
        })
    }

    /// Bind a raw `vk::ImageView` to a [`ComputeBindingKind::SampledImage`]
    /// slot. See [`VulkanComputeKernelInner::stage_sampled_image_view`].
    pub fn set_sampled_image_view(
        &self,
        binding: u32,
        view: vk::ImageView,
        layout: SampledImageReadLayout,
    ) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| {
            kernel.stage_sampled_image_view(staged, binding, view, layout)
        })
    }

    /// Bind a raw `vk::ImageView` to a [`ComputeBindingKind::StorageImage`]
    /// slot. See [`VulkanComputeKernelInner::stage_storage_image_view`].
    pub fn set_storage_image_view(&self, binding: u32, view: vk::ImageView) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| {
            kernel.stage_storage_image_view(staged, binding, view)
        })
    }

    /// Upload push-constant bytes.
    pub fn set_push_constants(&self, bytes: &[u8]) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| kernel.stage_push_constants(staged, bytes))
    }

    /// Convenience: re-interprets `&T` as a byte slice and forwards
    /// to [`Self::set_push_constants`].
    pub fn set_push_constants_value<T: Copy>(&self, value: &T) -> Result<()> {
        self.stage_on_the_kernel(|kernel, staged| kernel.stage_push_constants_value(staged, value))
    }

    /// Dispatch the kernel with the given workgroup counts.
    pub fn dispatch(
        &self,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    ) -> Result<()> {
        self.host_inner()
            .dispatch(group_count_x, group_count_y, group_count_z)
    }

    /// Stage one dispatch's bindings apart from the kernel's own, so another
    /// thread dispatching this kernel meanwhile binds into its own dispatch.
    /// This kernel's own `set_*` methods and [`Self::dispatch`] share one
    /// staging, so they suit one thread.
    #[must_use = "a dispatch runs nothing until it is dispatched or recorded"]
    pub fn begin_dispatch(&self) -> ComputeKernelDispatch<'_> {
        ComputeKernelDispatch::of(self)
    }

    /// Record bind + push-constants + dispatch into a caller-owned
    /// command buffer. Crate-private surface; engine-internal callers
    /// only (`RgbToNv12Converter::convert`, `Nv12ToRgbConverter::convert`).
    pub(crate) fn record(
        &self,
        command_buffer: vk::CommandBuffer,
        counting_its_rays: Option<PassCountingItsRays>,
        group_x: u32,
        group_y: u32,
        group_z: u32,
    ) -> Result<()> {
        self.host_inner()
            .record(command_buffer, counting_its_rays, group_x, group_y, group_z)
    }

    /// Kernel's declared binding shape.
    pub fn bindings(&self) -> Vec<ComputeBindingSpec> {
        self.host_inner().bindings().to_vec()
    }

    /// Push-constant range size in bytes. Cached POD.
    pub fn push_constant_size(&self) -> u32 {
        self.cached_push_constant_size
    }
}

impl VulkanComputeKernel {
    /// A weak reference to the kernel, upgraded by a test to see whether the
    /// kernel was destroyed.
    #[cfg(test)]
    pub(crate) fn downgrade(&self) -> std::sync::Weak<VulkanComputeKernelInner> {
        // SAFETY: `handle` is `Arc::into_raw(Arc<VulkanComputeKernelInner>)`,
        // and the `Arc` rebuilt here is never dropped, so the count is unchanged.
        let kernel = std::mem::ManuallyDrop::new(unsafe {
            Arc::from_raw(self.handle as *const VulkanComputeKernelInner)
        });
        Arc::downgrade(&kernel)
    }
}

impl Clone for VulkanComputeKernel {
    fn clone(&self) -> Self {
        if !self.handle.is_null() {
            // SAFETY: `handle` is `Arc::into_raw(Arc<VulkanComputeKernelInner>)`;
            // the increment in `Clone` and this decrement are balanced.
            unsafe {
                Arc::increment_strong_count(self.handle as *const VulkanComputeKernelInner);
            }
        }
        Self {
            handle: self.handle,
            cached_push_constant_size: self.cached_push_constant_size,
            _reserved_padding: self._reserved_padding,
        }
    }
}

impl Drop for VulkanComputeKernel {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `handle` is `Arc::into_raw(Arc<VulkanComputeKernelInner>)`;
            // the increment in `Clone` and this decrement are balanced.
            unsafe {
                Arc::decrement_strong_count(self.handle as *const VulkanComputeKernelInner);
            }
        }
    }
}

impl std::fmt::Debug for VulkanComputeKernel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VulkanComputeKernel").finish()
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod layout_tests {
    use super::*;

    #[test]
    fn vulkan_compute_kernel_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<VulkanComputeKernel>();
    }
}

#[cfg(test)]
mod tests;
