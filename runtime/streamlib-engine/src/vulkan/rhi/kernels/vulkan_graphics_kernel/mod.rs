// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Vulkan graphics-kernel RHI: multi-stage shader pipeline + descriptor-set
//! ring + per-frame draw primitives.
//!
//! Mirrors [`crate::vulkan::rhi::kernels::vulkan_compute_kernel::VulkanComputeKernel`] for graphics
//! pipelines: declare the stages and binding shape once, the kernel reflects
//! every stage's SPIR-V on construction, validates the merged declaration
//! against the shaders, and exposes typed setters by draw.
//!
//! A draw stages its bindings on the value [`VulkanGraphicsKernel::begin_draw`]
//! answers, and a [`crate::vulkan::rhi::RhiCommandRecorder`] records it: the
//! kernel records and submits nothing of its own. Layout transitions on inputs
//! stay the caller's.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use std::ffi::c_void;

use crate::core::rhi::{
    BufferUsages, DrawCall, DrawIndexedCall, GraphicsBindingKind, GraphicsBindingSpec,
    GraphicsKernelDescriptor, GraphicsPipelineState, IndexRange, IndexType, MeshesOfADraw, Texture,
    VertexInputState, VulkanLayout,
};
use crate::core::{Error, Result};

use crate::vulkan::rhi::kernels::vulkan_kernel_capability_refusal::KernelDescriptorPoolKind;
use crate::vulkan::rhi::{
    HostVulkanDevice, HostVulkanQueueSubmissionsUsingAResource, VulkanBufferLike,
};
use bindings_staged_in_order::BindingsStagedInOrder;
use pipeline_state_conversions::index_type_to_vk;

/// The fewest bytes a uniform buffer a kernel fills is made with.
const SMALLEST_UNIFORM_BUFFER_BYTES: u64 = 16;

/// Rich data backing a [`VulkanGraphicsKernel`], reached through the
/// kernel's opaque handle.
pub(crate) struct VulkanGraphicsKernelInner {
    label: String,
    vulkan_device: Arc<HostVulkanDevice>,
    device: vulkanalia::Device,
    bindings: Vec<GraphicsBindingSpec>,
    push_constant_size: u32,
    push_constant_stages: vk::ShaderStageFlags,
    pipeline_state: GraphicsPipelineState,
    descriptor_sets_in_flight: u32,
    /// The kind of pool `descriptor_sets` come from, as its layout names too.
    descriptor_pool_kind: KernelDescriptorPoolKind,
    /// The pipeline, its layouts and samplers, shared with every kernel built
    /// over it with a descriptor ring of its own.
    shared_pipeline: Arc<KernelPipelineSharedByItsDescriptorRings>,
    /// `None` for a kernel whose pixels print nothing.
    adding_up_what_it_tells:
        Option<Arc<pipeline_adding_up_what_it_tells::PipelineAddingUpWhatItTellsOnceBuilt>>,
    /// The pool this kernel's descriptor ring is allocated from, its own.
    descriptor_pool: vk::DescriptorPool,
    /// Ring of descriptor sets, one per `descriptor_sets_in_flight` slot.
    descriptor_sets: Vec<vk::DescriptorSet>,
    /// The bytes each uniform buffer the shaders declare holds, by binding.
    uniform_block_sizes: BTreeMap<u32, u32>,
    /// The host-visible buffer this kernel fills for each uniform buffer of
    /// each descriptor-ring slot, by `(slot, binding)`: made on its
    /// first fill, and rewritten only by a later draw through the same slot.
    uniform_buffers_filled: Mutex<HashMap<(u32, u32), crate::core::rhi::Buffer>>,
    /// Every submission that recorded this kernel's pipeline or descriptor
    /// sets, noted by each command recorder that recorded a pass of it. Its
    /// drop waits for these alone, and lets go of the shared pipeline only
    /// then.
    submissions_using_it: HostVulkanQueueSubmissionsUsingAResource,
    /// How many rendering scopes were begun with a pass of this kernel first.
    #[cfg(test)]
    pub(crate) rendering_scopes_begun: std::sync::atomic::AtomicU64,
}

/// What one draw has staged: its bindings, push constants and geometry.
#[derive(Clone)]
pub(crate) struct PendingState {
    bindings: BindingsStagedInOrder,
    push_constants: Vec<u8>,
    vertex_buffers: HashMap<u32, BoundBuffer>,
    index_buffer: Option<BoundIndexBuffer>,
    /// The stretches of the index buffer an indexed draw reads in place of
    /// the one its call names, one draw of each in order.
    index_ranges: Option<Arc<[IndexRange]>>,
    /// The indexed draw taken apart by the meshes it draws, recorded so where
    /// each is counted.
    meshes: Option<Arc<MeshesOfADraw>>,
    /// The view the draw reads the rate it shades each tile at through.
    shading_rates: Option<vk::ImageView>,
}

impl PendingState {
    pub(crate) fn new() -> Self {
        Self {
            bindings: BindingsStagedInOrder::default(),
            push_constants: Vec::new(),
            vertex_buffers: HashMap::new(),
            index_buffer: None,
            index_ranges: None,
            meshes: None,
            shading_rates: None,
        }
    }

    /// Have an indexed draw read `ranges` of the index buffer.
    pub(crate) fn read_the_index_ranges(&mut self, ranges: Arc<[IndexRange]>) {
        self.index_ranges = Some(ranges);
    }

    /// Count each of `meshes` of an indexed draw by itself, where the
    /// recorder counts.
    pub(crate) fn count_apart(&mut self, meshes: Arc<MeshesOfADraw>) {
        self.meshes = Some(meshes);
    }

    /// Have the draw shade each tile at the rate `view` holds of it.
    pub(crate) fn shade_at_the_rates_of(&mut self, view: vk::ImageView) {
        self.shading_rates = Some(view);
    }
}

#[derive(Clone, Copy)]
enum BindingResource {
    Buffer {
        buffer: vk::Buffer,
        size: vk::DeviceSize,
    },
    SampledImage {
        view: vk::ImageView,
        sampler: vk::Sampler,
    },
    StorageImage {
        view: vk::ImageView,
    },
}

#[derive(Clone, Copy)]
struct BoundBuffer {
    buffer: vk::Buffer,
    offset: vk::DeviceSize,
}

#[derive(Clone, Copy)]
struct BoundIndexBuffer {
    buffer: vk::Buffer,
    offset: vk::DeviceSize,
    index_type: vk::IndexType,
}

/// One color attachment of an offscreen pass: one mip level of one array
/// layer of a texture of the color format the pipeline declares at its
/// position, that level at least the pass's extent.
pub struct OffscreenColorTarget<'a> {
    pub texture: &'a Texture,
    /// The mip level the pass draws into: 0 for the full-size image, or a
    /// smaller level of a texture with a chain; see
    /// [`VulkanGraphicsKernelInner::check_an_offscreen_pass`].
    pub mip_level: u32,
    /// The array layer the pass draws into: 0 for a flat texture, or one of
    /// a cube's six faces in the order +X, -X, +Y, -Y, +Z, -Z.
    pub array_layer: u32,
    /// What the attachment holds when the pass starts drawing.
    pub start: OffscreenAttachmentStart<[f32; 4]>,
}

/// The depth attachment of an offscreen pass: a texture of the depth format
/// the kernel's pipeline declares, at least the pass's extent.
pub struct OffscreenDepthTarget<'a> {
    pub texture: &'a Texture,
    /// What the attachment holds when the pass starts drawing: cleared to a
    /// depth — 1.0, the far plane, for a `Less` or `LessOrEqual` test — or
    /// kept, so this pass is tested against what an earlier pass wrote.
    pub start: OffscreenAttachmentStart<f32>,
}

/// What an offscreen attachment holds when its pass starts drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OffscreenAttachmentStart<V> {
    /// Every pixel starts at this value; what the attachment held is
    /// discarded. The image enters from UNDEFINED, which would discard every
    /// level of a texture with a mip chain, so a multi-level target is
    /// refused this start and takes [`Self::ClearLevelTo`] instead.
    ClearTo(V),
    /// The pixels the attachment holds are drawn over. `layout_now` is the
    /// layout its image is in when the pass is recorded, which the pass's
    /// entry barrier leaves without discarding the contents.
    Keep { layout_now: VulkanLayout },
    /// Every pixel of the drawn level starts at `value`, and the image's
    /// other mip levels keep what they hold. `layout_now` is the layout every
    /// level is in when the pass is recorded, which the entry barrier leaves
    /// without discarding any level; UNDEFINED when the texture holds nothing
    /// yet.
    ClearLevelTo { value: V, layout_now: VulkanLayout },
    /// The pass draws every pixel it means to keep, so what the drawn level
    /// held is not kept. `layout_now` is as for [`Self::ClearLevelTo`].
    DontCare { layout_now: VulkanLayout },
}

impl<V> OffscreenAttachmentStart<V> {
    /// The layout an attachment starting so enters its pass from: UNDEFINED
    /// for one the pass clears whole, which discards what it held, and the
    /// layout it is in for any other.
    pub(crate) fn layout_it_enters_from(&self) -> VulkanLayout {
        match self {
            Self::ClearTo(_) => VulkanLayout::UNDEFINED,
            Self::Keep { layout_now }
            | Self::ClearLevelTo { layout_now, .. }
            | Self::DontCare { layout_now } => *layout_now,
        }
    }
}

/// What a rendering scope leaves of an attachment as it ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AttachmentStore {
    #[default]
    Stored,
    /// What was drawn is not kept: nothing reads it.
    NotStored,
    /// No draw of the scope wrote it, so it holds what it did, and other work
    /// may read it meanwhile.
    LeftAsItWas,
}

/// Draw variant of an offscreen pass.
#[derive(Clone, Copy)]
pub enum OffscreenDraw {
    Draw(DrawCall),
    DrawIndexed(DrawIndexedCall),
}

mod bindings_staged_in_order;
mod descriptor_ring_of_its_own;
mod kernel_construction;
mod offscreen_attachment_entry;
mod offscreen_drawing;
mod pipeline_adding_up_what_it_tells;
mod pipeline_creation;
mod pipeline_state_conversions;
mod spirv_validation;
mod staged_graphics_draw_bindings;

use crate::vulkan::rhi::kernels::kernel_pipeline_shared_by_its_descriptor_rings::KernelPipelineSharedByItsDescriptorRings;
pub(crate) use offscreen_drawing::{DrawCountedByItsMeshes, OffscreenPassChecked};
pub use staged_graphics_draw_bindings::StagedGraphicsDrawBindings;

impl VulkanGraphicsKernelInner {
    /// Bindings declared at construction time.
    pub(crate) fn bindings(&self) -> &[GraphicsBindingSpec] {
        &self.bindings
    }

    /// Push-constant size in bytes (0 if the kernel has none).
    pub(crate) fn push_constant_size(&self) -> u32 {
        self.push_constant_size
    }

    /// Every submission that recorded this kernel, which a command recorder
    /// recording a pass of it notes its own submission on.
    pub(crate) fn submissions_using_it(&self) -> &HostVulkanQueueSubmissionsUsingAResource {
        &self.submissions_using_it
    }

    /// Number of descriptor sets in the ring.
    pub(crate) fn descriptor_sets_in_flight(&self) -> u32 {
        self.descriptor_sets_in_flight
    }

    /// Stage a sampled texture into `staged` as element `element` of the
    /// array at `binding`, read through the binding's sampler; element 0 of a
    /// binding of one texture is that texture. Element 0 is set before a draw,
    /// and an element left unset reads element 0's texture.
    pub(crate) fn stage_sampled_texture_element(
        &self,
        staged: &mut PendingState,
        binding: u32,
        element: u32,
        texture: &Texture,
    ) -> Result<()> {
        let spec = self.expect_kind(binding, GraphicsBindingKind::SampledTexture)?;
        if element >= spec.count {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': binding {binding} holds {} textures, so it has no element \
                 {element}",
                self.label, spec.count
            )));
        }
        use crate::host_rhi::HostTextureExt;
        let view = texture.vulkan_inner().image_view()?;
        let sampler = self.shared_pipeline.samplers.sampler_for(spec.sampler)?;
        staged.bindings.set(
            binding,
            element,
            BindingResource::SampledImage { view, sampler },
        );
        Ok(())
    }

    /// Stage a storage buffer into `staged` at `binding`: a
    /// [`crate::core::rhi::Buffer`] created for storage, or a
    /// [`crate::core::rhi::PixelBuffer`].
    pub(crate) fn stage_storage_buffer(
        &self,
        staged: &mut PendingState,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.expect_kind(binding, GraphicsBindingKind::StorageBuffer)?;
        let (vk_buf, size) =
            buffer.vk_buffer_bound_as(BufferUsages::STORAGE, || self.binding_site(binding))?;
        staged.bindings.set(
            binding,
            0,
            BindingResource::Buffer {
                buffer: vk_buf,
                size,
            },
        );
        Ok(())
    }

    fn stage_uniform_buffer(
        &self,
        staged: &mut PendingState,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.expect_kind(binding, GraphicsBindingKind::UniformBuffer)?;
        let (vk_buf, size) =
            buffer.vk_buffer_bound_as(BufferUsages::UNIFORM, || self.binding_site(binding))?;
        staged.bindings.set(
            binding,
            0,
            BindingResource::Buffer {
                buffer: vk_buf,
                size,
            },
        );
        Ok(())
    }

    /// Stage a storage image into `staged` at `binding`: level 0 of
    /// `texture`, through a view of that level alone.
    pub(crate) fn stage_storage_image(
        &self,
        staged: &mut PendingState,
        binding: u32,
        texture: &Texture,
    ) -> Result<()> {
        self.expect_kind(binding, GraphicsBindingKind::StorageImage)?;
        use crate::host_rhi::HostTextureExt;
        let view = texture.vulkan_inner().image_view_of_level(0)?;
        staged
            .bindings
            .set(binding, 0, BindingResource::StorageImage { view });
        Ok(())
    }

    /// The bytes the uniform buffer at `binding` holds, as the shaders lay it
    /// out; `None` for a binding that is no uniform buffer.
    pub(crate) fn uniform_block_size(&self, binding: u32) -> Option<u32> {
        self.uniform_block_sizes.get(&binding).copied()
    }

    /// Refuse filling the uniform buffer at `binding` with `len` bytes when
    /// the shaders lay it out over more. A uniform buffer reflection gave no
    /// size, as one outside descriptor set 0, takes any length.
    pub(crate) fn refuse_a_short_uniform_fill(&self, binding: u32, len: usize) -> Result<()> {
        let holds = self.uniform_block_size(binding).unwrap_or(0) as usize;
        if len < holds {
            let name = self
                .bindings
                .iter()
                .find(|spec| spec.binding == binding)
                .and_then(|spec| spec.name.as_deref())
                .map_or_else(
                    || format!("at binding {binding}"),
                    |name| format!("`{name}`"),
                );
            return Err(Error::GpuError(format!(
                "uniform buffer {name} holds {holds} bytes as the shaders lay it out, and the \
                 draw filled {len}"
            )));
        }
        Ok(())
    }

    /// Fill the buffer this kernel holds for the uniform buffer at `binding`
    /// of descriptor-ring slot `slot` with `bytes`, and stage it into
    /// `staged`. The slot's previous draw has retired before the slot is
    /// filled again, so nothing on the GPU reads the buffer while it is
    /// rewritten.
    pub(super) fn fill_and_stage_the_uniform_buffer_of_slot(
        &self,
        slot: u32,
        binding: u32,
        bytes: &[u8],
        staged: &mut PendingState,
    ) -> Result<()> {
        let key = (slot, binding);
        let mut filled = self.uniform_buffers_filled.lock();
        if filled
            .get(&key)
            .is_none_or(|held| (held.byte_size() as usize) < bytes.len())
        {
            let buffer = crate::core::rhi::Buffer::new_host_visible(
                &self.vulkan_device,
                (bytes.len() as u64).max(SMALLEST_UNIFORM_BUFFER_BYTES),
                BufferUsages::UNIFORM,
            )?;
            filled.insert(key, buffer);
        }
        let buffer = filled
            .get(&key)
            .ok_or_else(|| Error::GpuError("a uniform buffer just made is not held".to_string()))?;
        buffer.write_from(bytes)?;
        self.stage_uniform_buffer(staged, binding, buffer)
    }

    /// Stage push constants into `staged`. Size must match the kernel's
    /// declared `push_constants.size`.
    pub(crate) fn stage_push_constants(
        &self,
        staged: &mut PendingState,
        bytes: &[u8],
    ) -> Result<()> {
        if bytes.len() as u32 != self.push_constant_size {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': push-constant size mismatch — got {} bytes, kernel declares {}",
                self.label,
                bytes.len(),
                self.push_constant_size
            )));
        }
        staged.push_constants = bytes.to_vec();
        Ok(())
    }

    /// Stage a vertex buffer into `staged` at `binding`. `binding` must match
    /// a `VertexInputBinding` declared in the pipeline's vertex input state,
    /// and the buffer created for vertices.
    pub(crate) fn stage_vertex_buffer(
        &self,
        staged: &mut PendingState,
        binding: u32,
        buffer: &(impl VulkanBufferLike + ?Sized),
        offset: u64,
    ) -> Result<()> {
        match &self.pipeline_state.vertex_input {
            VertexInputState::None => {
                return Err(Error::GpuError(format!(
                    "Graphics kernel '{}': set_vertex_buffer called but pipeline has no vertex input bindings",
                    self.label
                )));
            }
            VertexInputState::Buffers { bindings, .. } => {
                if !bindings.iter().any(|b| b.binding == binding) {
                    return Err(Error::GpuError(format!(
                        "Graphics kernel '{}': vertex binding {binding} not declared in pipeline",
                        self.label
                    )));
                }
            }
        }
        let (vk_buf, _) =
            buffer.vk_buffer_bound_as(BufferUsages::VERTEX, || self.binding_site(binding))?;
        staged.vertex_buffers.insert(
            binding,
            BoundBuffer {
                buffer: vk_buf,
                offset,
            },
        );
        Ok(())
    }

    /// Stage an index buffer into `staged`: a [`crate::core::rhi::Buffer`]
    /// created for indices.
    pub(crate) fn stage_index_buffer(
        &self,
        staged: &mut PendingState,
        buffer: &(impl VulkanBufferLike + ?Sized),
        offset: u64,
        index_type: IndexType,
    ) -> Result<()> {
        let (vk_buf, _) = buffer.vk_buffer_bound_as(BufferUsages::INDEX, || {
            format!("Graphics kernel '{}' index buffer", self.label)
        })?;
        staged.index_buffer = Some(BoundIndexBuffer {
            buffer: vk_buf,
            offset,
            index_type: index_type_to_vk(index_type),
        });
        Ok(())
    }

    /// How a refusal names `binding` of this kernel.
    fn binding_site(&self, binding: u32) -> String {
        format!("Graphics kernel '{}' binding {binding}", self.label)
    }

    /// The spec of `binding`, refused when the kernel declares none there or
    /// declares it as another kind than `expected`.
    fn expect_kind(
        &self,
        binding: u32,
        expected: GraphicsBindingKind,
    ) -> Result<&GraphicsBindingSpec> {
        let spec = self
            .bindings
            .iter()
            .find(|b| b.binding == binding)
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "Graphics kernel '{}': binding {binding} not declared",
                    self.label
                ))
            })?;
        if spec.kind != expected {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': binding {binding} declared as {:?}, but {expected:?} was set",
                self.label, spec.kind
            )));
        }
        Ok(spec)
    }

    /// Refuse `slot` when the kernel's descriptor ring holds no such slot.
    fn refuse_a_slot_past_the_ring(&self, slot: u32) -> Result<()> {
        if slot >= self.descriptor_sets_in_flight {
            return Err(Error::GpuError(format!(
                "Graphics kernel '{}': descriptor-ring slot {slot} out of range (ring depth {})",
                self.label, self.descriptor_sets_in_flight
            )));
        }
        Ok(())
    }
}

impl Drop for VulkanGraphicsKernelInner {
    fn drop(&mut self) {
        let Ok(uniform_buffers_filled) = self.submissions_using_it.wait_before_it_is_destroyed(
            &self.vulkan_device,
            format_args!("Graphics kernel '{}'", self.label),
            std::mem::take(self.uniform_buffers_filled.get_mut()),
        ) else {
            // Work that may still read the pipeline is pending, so both its
            // pipelines are leaked with this kernel's own objects.
            std::mem::forget(Arc::clone(&self.shared_pipeline));
            std::mem::forget(self.adding_up_what_it_tells.clone());
            return;
        };
        unsafe {
            self.device
                .destroy_descriptor_pool(self.descriptor_pool, None);
        }
        drop(uniform_buffers_filled);
    }
}

// Vulkan handles in this struct are protected at the granularity the API
// promises:
//   - the shared pipeline's handles are immutable after construction.
//   - `descriptor_pool` is only updated through `update_descriptor_sets`,
//     which the spec permits as long as the set being updated isn't being
//     used by an in-flight command buffer (caller's responsibility — that's
//     why a recording draws through a slot it picked).
//   - `descriptor_sets[i]` is owned by whichever recording draws through slot
//     `i`, which its caller answers for.
unsafe impl Send for VulkanGraphicsKernelInner {}
unsafe impl Sync for VulkanGraphicsKernelInner {}

impl std::fmt::Debug for VulkanGraphicsKernelInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VulkanGraphicsKernelInner")
            .field("label", &self.label)
            .field("bindings", &self.bindings)
            .field("push_constant_size", &self.push_constant_size)
            .field("descriptor_sets_in_flight", &self.descriptor_sets_in_flight)
            .finish()
    }
}

// =============================================================================
// Public handle
// =============================================================================

/// Graphics kernel — a layout-stable `#[repr(C)]` handle. Mirrors
/// `VulkanComputeKernel`'s shape: an opaque handle to the inner Arc plus
/// cached PODs.
#[repr(C)]
pub struct VulkanGraphicsKernel {
    /// Opaque handle to the host's `Arc<VulkanGraphicsKernelInner>`.
    pub(crate) handle: *const c_void,
    /// Cached push-constant size in bytes. Set at construction.
    pub(crate) cached_push_constant_size: u32,
    /// Cached descriptor-set ring depth. Set at construction.
    pub(crate) cached_descriptor_sets_in_flight: u32,
}

unsafe impl Send for VulkanGraphicsKernel {}
unsafe impl Sync for VulkanGraphicsKernel {}

impl VulkanGraphicsKernel {
    pub fn new(
        vulkan_device: &Arc<HostVulkanDevice>,
        descriptor: &GraphicsKernelDescriptor<'_>,
    ) -> Result<Self> {
        let inner = VulkanGraphicsKernelInner::new(vulkan_device, descriptor)?;
        Ok(Self::from_arc_into_raw(Arc::new(inner)))
    }

    /// [`Self::new`], keeping the pipeline's on-disk cache in the project's
    /// `pipeline_cache_directory_of_its_project` when one is given.
    pub fn new_caching_its_pipeline_in(
        vulkan_device: &Arc<HostVulkanDevice>,
        descriptor: &GraphicsKernelDescriptor<'_>,
        pipeline_cache_directory_of_its_project: Option<&Path>,
    ) -> Result<Self> {
        let inner = VulkanGraphicsKernelInner::new_caching_its_pipeline_in(
            vulkan_device,
            descriptor,
            pipeline_cache_directory_of_its_project,
        )?;
        Ok(Self::from_arc_into_raw(Arc::new(inner)))
    }

    pub(crate) fn from_arc_into_raw(arc: Arc<VulkanGraphicsKernelInner>) -> Self {
        let cached_push_constant_size = arc.push_constant_size();
        let cached_descriptor_sets_in_flight = arc.descriptor_sets_in_flight();
        let handle = Arc::into_raw(arc) as *const c_void;
        Self {
            handle,
            cached_push_constant_size,
            cached_descriptor_sets_in_flight,
        }
    }

    pub(crate) fn host_inner(&self) -> &VulkanGraphicsKernelInner {
        unsafe { &*(self.handle as *const VulkanGraphicsKernelInner) }
    }

    /// Kernel's declared binding shape.
    pub fn bindings(&self) -> Vec<GraphicsBindingSpec> {
        self.host_inner().bindings().to_vec()
    }

    /// Push-constant range size in bytes. Cached POD.
    pub fn push_constant_size(&self) -> u32 {
        self.cached_push_constant_size
    }

    /// Descriptor-set ring depth. Cached POD.
    pub fn descriptor_sets_in_flight(&self) -> u32 {
        self.cached_descriptor_sets_in_flight
    }

    /// The vertex buffers the pipeline pulls from and the attributes it reads
    /// out of them, as declared at construction.
    pub fn vertex_input(&self) -> &crate::core::rhi::VertexInputState {
        &self.host_inner().pipeline_state.vertex_input
    }

    /// How the pipeline assembles vertices into primitives, as declared at
    /// construction.
    pub(crate) fn topology(&self) -> crate::core::rhi::PrimitiveTopology {
        self.host_inner().pipeline_state.topology
    }

    /// Whether triangles drawn in another order may draw another picture: what is nearest is seen
    /// whatever comes first only where each writes its depth and blends with nothing.
    pub(crate) fn draws_by_the_order_of_its_triangles(&self) -> bool {
        let pipeline_state = &self.host_inner().pipeline_state;
        !pipeline_state.depth_stencil.writes_depth()
            || matches!(
                pipeline_state.color_blend,
                crate::core::rhi::ColorBlendState::Enabled(_)
            )
    }

    /// The depth test the pipeline runs, as declared at construction.
    pub fn depth_stencil(&self) -> crate::core::rhi::DepthStencilState {
        self.host_inner().pipeline_state.depth_stencil
    }

    /// The format of each color attachment and of the depth attachment the
    /// pipeline renders into, as declared at construction.
    pub fn attachment_formats(&self) -> &crate::core::rhi::AttachmentFormats {
        &self.host_inner().pipeline_state.attachment_formats
    }

    /// The bytes the uniform buffer at `binding` holds, as the shaders lay it
    /// out; `None` for a binding that is no uniform buffer.
    pub fn uniform_block_size(&self, binding: u32) -> Option<u32> {
        self.host_inner().uniform_block_size(binding)
    }

    /// Refuse filling the uniform buffer at `binding` with `len` bytes; see
    /// [`VulkanGraphicsKernelInner::refuse_a_short_uniform_fill`].
    pub fn refuse_a_short_uniform_fill(&self, binding: u32, len: usize) -> Result<()> {
        self.host_inner().refuse_a_short_uniform_fill(binding, len)
    }
}

impl Clone for VulkanGraphicsKernel {
    fn clone(&self) -> Self {
        if !self.handle.is_null() {
            // SAFETY: `handle` is `Arc::into_raw(Arc<VulkanGraphicsKernelInner>)`;
            // the increment in `Clone` and this decrement are balanced.
            unsafe {
                Arc::increment_strong_count(self.handle as *const VulkanGraphicsKernelInner);
            }
        }
        Self {
            handle: self.handle,
            cached_push_constant_size: self.cached_push_constant_size,
            cached_descriptor_sets_in_flight: self.cached_descriptor_sets_in_flight,
        }
    }
}

impl Drop for VulkanGraphicsKernel {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `handle` is `Arc::into_raw(Arc<VulkanGraphicsKernelInner>)`;
            // the increment in `Clone` and this decrement are balanced.
            unsafe {
                Arc::decrement_strong_count(self.handle as *const VulkanGraphicsKernelInner);
            }
        }
    }
}

impl std::fmt::Debug for VulkanGraphicsKernel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VulkanGraphicsKernel").finish()
    }
}

#[cfg(test)]
mod tests;
