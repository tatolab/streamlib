// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list lowered, with the resources one submission binds to its
//! table, into passes any recording records with nothing else to look up.

use super::*;

use super::pass_declaration::{
    AccessUsage, ClearValue, ComputePass, DeclaredResource, DeclaredResourceKind,
    DeclaredTextureDescriptor, ExportedTexture, HistoryView, LoadOp, NamedResource,
    PassDeclaration, PassIndex, PassKind, PassList, RasterDraw, RasterPass, ResourceAccess,
    ResourceIndex,
};
use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::surfaces_and_their_stores::surface_to_surface_copy::ResolvedSurfaceCopy;
use crate::vulkan::rhi::{OffscreenDraw, StagedKernelBindings};

mod mip_chain_fill;
mod whole_texture_clear;

pub(crate) use mip_chain_fill::LoweredMipChainFill;
use mip_chain_fill::lower_a_mip_chain_fill;
pub(crate) use whole_texture_clear::LoweredClear;
use whole_texture_clear::lower_a_clear;

/// What one index of a pass list's table names for one submission.
#[derive(Clone)]
pub(crate) enum BoundResource {
    Texture(TextureRegistration),
    StorageBuffer(crate::core::rhi::Buffer),
    /// A buffer of vertices or indices a draw pulls from.
    GeometryBuffer(crate::core::rhi::Buffer),
    PixelBuffer(crate::core::rhi::PixelBuffer),
}

impl BoundResource {
    /// The kind of resource a table declares this as.
    pub(crate) fn kind(&self) -> DeclaredResourceKind {
        match self {
            Self::Texture(_) => DeclaredResourceKind::Texture,
            Self::StorageBuffer(_) => DeclaredResourceKind::StorageBuffer,
            Self::GeometryBuffer(_) => DeclaredResourceKind::GeometryBuffer,
            Self::PixelBuffer(_) => DeclaredResourceKind::PixelBuffer,
        }
    }

    /// This resource as a surface copy takes one; `None` for a geometry
    /// buffer, which no copy names.
    fn as_a_surface_backing(&self) -> Option<ResolvedSurfaceBacking> {
        match self {
            Self::Texture(registration) => Some(ResolvedSurfaceBacking::RegisteredTexture(
                registration.clone(),
            )),
            Self::PixelBuffer(pixel_buffer) => {
                Some(ResolvedSurfaceBacking::PixelBuffer(pixel_buffer.clone()))
            }
            Self::StorageBuffer(buffer) => {
                Some(ResolvedSurfaceBacking::StorageBuffer(buffer.clone()))
            }
            Self::GeometryBuffer(_) => None,
        }
    }

    /// The allocation this resource names, whichever wrapper resolved it.
    fn allocation(&self) -> BoundAllocation {
        use crate::vulkan::rhi::VulkanBufferLike as _;
        match self {
            Self::Texture(registration) => BoundAllocation::TextureRegistration(
                std::ptr::from_ref(registration.host_inner()) as usize,
            ),
            Self::StorageBuffer(buffer) | Self::GeometryBuffer(buffer) => {
                BoundAllocation::Buffer(buffer.vk_buffer())
            }
            Self::PixelBuffer(pixel_buffer) => BoundAllocation::Buffer(pixel_buffer.vk_buffer()),
        }
    }
}

impl From<ResolvedSurfaceBacking> for BoundResource {
    /// The resource a surface resolved to `backing` is bound as.
    fn from(backing: ResolvedSurfaceBacking) -> Self {
        match backing {
            ResolvedSurfaceBacking::RegisteredTexture(registration) => Self::Texture(registration),
            ResolvedSurfaceBacking::PixelBuffer(pixel_buffer) => Self::PixelBuffer(pixel_buffer),
            ResolvedSurfaceBacking::StorageBuffer(buffer) => Self::StorageBuffer(buffer),
        }
    }
}

/// The allocation a bound resource names: for a texture its registration,
/// whose layout the recording tracks, and for a buffer of any kind its
/// Vulkan buffer, so one buffer named as two kinds is one resource, refused
/// as the wrong kind where a pass names it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum BoundAllocation {
    TextureRegistration(usize),
    Buffer(vulkanalia::vk::Buffer),
}

/// The resource each index of a pass list's table names for one submission,
/// with the surface id it was resolved under. Built beside its list: each
/// allocation a surface resolves to is declared once, so every pass naming
/// it names one image or buffer the recording tracks.
#[derive(Default)]
pub(crate) struct PassListBoundForOneSubmission {
    list: PassList,
    bound: Vec<(String, BoundResource)>,
    index_of_each_surface_allocation: HashMap<(String, BoundAllocation), NamedResource>,
    /// The kernel each kernel id a pass names runs, for this submission.
    kernels: HashMap<String, BoundKernel>,
    /// How the engine holds each surface it holds for the list, by the
    /// surface id it resolves under; a surface not here is imported.
    held_by_the_engine: HashMap<String, SurfaceHeldByTheEngine>,
    /// The one index each temporal history the list names is declared under,
    /// by its name.
    index_of_each_history: HashMap<String, ResourceIndex>,
    /// The resource each view of a temporal history names.
    each_history_view: HashMap<(ResourceIndex, HistoryView), (String, BoundResource)>,
}

/// How the engine holds a surface it holds for one pass list, rather than
/// the helper.
#[derive(Clone, Debug)]
pub(crate) enum SurfaceHeldByTheEngine {
    /// The frame of a node output pool the engine picked for this list.
    Exported(ExportedTexture),
    /// A texture held for the node's lists, written and read within one.
    Transient(DeclaredTextureDescriptor),
    /// One of the two textures of the temporal history `name`.
    TemporalHistory {
        name: String,
        view: HistoryView,
        descriptor: DeclaredTextureDescriptor,
    },
}

/// The kernel a pass list's kernel id names for one submission.
#[derive(Clone)]
pub(crate) enum BoundKernel {
    Graphics(Arc<crate::vulkan::rhi::VulkanGraphicsKernel>),
    Compute(Arc<crate::vulkan::rhi::VulkanComputeKernel>),
}

impl PassListBoundForOneSubmission {
    /// What the list's accesses name `resource`, resolved for the surface
    /// `surface_id`, by: an index declared as imported the first time the
    /// surface is named with that allocation; a surface named again with the
    /// same allocation keeps its one index, and one named with another
    /// allocation, as a surface backed both by a pool frame and by a
    /// registered texture is, takes an index of its own, so each pass names
    /// the backing it resolved.
    ///
    /// A surface the engine holds for the list, as [`Self::hold_the_surface`]
    /// noted, is declared as it holds it: an exported frame or a transient
    /// under its own index, and both textures of one temporal history under
    /// the history's one index, each named with the view its surface is.
    pub(crate) fn resource_of_the_surface(
        &mut self,
        surface_id: &str,
        resource: BoundResource,
    ) -> NamedResource {
        let key = (surface_id.to_owned(), resource.allocation());
        if let Some(named) = self.index_of_each_surface_allocation.get(&key) {
            return *named;
        }
        let named = match self.held_by_the_engine.get(surface_id) {
            Some(SurfaceHeldByTheEngine::TemporalHistory {
                name,
                view,
                descriptor,
            }) => {
                let (name, view, descriptor) = (name.clone(), *view, *descriptor);
                self.view_of_the_history(name, view, descriptor, surface_id, resource)
            }
            Some(SurfaceHeldByTheEngine::Exported(exported)) => {
                let declared = DeclaredResource::Exported(exported.clone());
                self.declare_under_an_index_of_its_own(surface_id, declared, resource)
            }
            Some(SurfaceHeldByTheEngine::Transient(descriptor)) => {
                let declared = DeclaredResource::Transient(*descriptor);
                self.declare_under_an_index_of_its_own(surface_id, declared, resource)
            }
            None => {
                let declared = DeclaredResource::Imported(resource.kind());
                self.declare_under_an_index_of_its_own(surface_id, declared, resource)
            }
        };
        self.index_of_each_surface_allocation.insert(key, named);
        named
    }

    /// Declare `resource`, resolved for `surface_id`, as `declared` under an
    /// index of its own.
    fn declare_under_an_index_of_its_own(
        &mut self,
        surface_id: &str,
        declared: DeclaredResource,
        resource: BoundResource,
    ) -> NamedResource {
        let index = self.list.declare_resource(surface_id, declared);
        self.bound.push((surface_id.to_owned(), resource));
        index.into()
    }

    /// Note that the engine holds the surface `surface_id` for the list as
    /// `held`, before any pass names it.
    pub(crate) fn hold_the_surface(&mut self, surface_id: String, held: SurfaceHeldByTheEngine) {
        self.held_by_the_engine.insert(surface_id, held);
    }

    /// `view` of the temporal history `name`, which `resource` resolved for
    /// `surface_id` is, the history declared under its one index the first
    /// time either view is named.
    fn view_of_the_history(
        &mut self,
        name: String,
        view: HistoryView,
        descriptor: DeclaredTextureDescriptor,
        surface_id: &str,
        resource: BoundResource,
    ) -> NamedResource {
        let index = match self.index_of_each_history.get(&name) {
            Some(index) => *index,
            None => {
                let index = self
                    .list
                    .declare_resource(name.clone(), DeclaredResource::TemporalHistory(descriptor));
                self.bound.push((surface_id.to_owned(), resource.clone()));
                self.index_of_each_history.insert(name, index);
                index
            }
        };
        self.each_history_view
            .insert((index, view), (surface_id.to_owned(), resource));
        NamedResource {
            index,
            history: Some(view),
        }
    }

    /// Each temporal history the list names, by name, and whether a pass of
    /// the list writes its current view.
    pub(crate) fn temporal_histories_and_whether_their_current_view_is_written(
        &self,
    ) -> impl Iterator<Item = (&str, bool)> {
        self.index_of_each_history.iter().map(|(name, index)| {
            let current_view_written = self
                .list
                .passes()
                .iter()
                .flat_map(|pass| &pass.accesses)
                .any(|access| {
                    access.resource == *index
                        && access.history == Some(HistoryView::Current)
                        && access.usage.writes()
                });
            (name.as_str(), current_view_written)
        })
    }

    /// The resource `access` names: for a temporal history, the texture of
    /// the view it names.
    fn bound_of_the_access(&self, access: &ResourceAccess) -> Result<&(String, BoundResource)> {
        match access.history {
            Some(view) => self
                .each_history_view
                .get(&(access.resource, view))
                .ok_or_else(|| {
                    Error::GpuError(format!(
                        "the {} view of {} is bound to nothing for this submission",
                        view.name(),
                        access.resource
                    ))
                }),
            None => self.bound(access.resource),
        }
    }

    /// Bind `kernel` to `kernel_id` for this submission, for every pass that
    /// names the id; an id bound again keeps the kernel it was first bound to.
    pub(crate) fn bind_the_kernel(
        &mut self,
        kernel_id: &str,
        kernel: impl FnOnce() -> BoundKernel,
    ) {
        if !self.kernels.contains_key(kernel_id) {
            self.kernels.insert(kernel_id.to_owned(), kernel());
        }
    }

    /// The kernel `kernel_id` is bound to; refused by name for one bound to
    /// none.
    fn kernel(&self, kernel_id: &str) -> Result<&BoundKernel> {
        self.kernels.get(kernel_id).ok_or_else(|| {
            Error::GpuError(format!(
                "kernel {kernel_id:?} is bound to no kernel for this submission"
            ))
        })
    }

    /// Add `pass` to run after every pass added before it; refused by name as
    /// [`PassList::push`] refuses it.
    pub(crate) fn push(&mut self, pass: PassDeclaration) -> Result<PassIndex> {
        self.list
            .push(pass)
            .map_err(|refusal| Error::GpuError(refusal.to_string()))
    }

    pub(crate) fn list(&self) -> &PassList {
        &self.list
    }

    /// The resource `index` names; refused by name for one the table does
    /// not hold, which a pushed pass never names.
    fn bound(&self, index: ResourceIndex) -> Result<&(String, BoundResource)> {
        self.bound.get(index.value() as usize).ok_or_else(|| {
            Error::GpuError(format!(
                "{index} is bound to nothing for this submission; the table binds {}",
                self.bound.len()
            ))
        })
    }

    /// Every storage buffer the list binds, with the surface id it was
    /// resolved under.
    pub(crate) fn storage_buffers_bound_with_their_surface_ids(
        &self,
    ) -> impl Iterator<Item = (&str, &crate::core::rhi::Buffer)> {
        self.bound
            .iter()
            .filter_map(|(surface_id, resource)| match resource {
                BoundResource::StorageBuffer(buffer) => Some((surface_id.as_str(), buffer)),
                _ => None,
            })
    }

    /// Every texture some pass draws, binds or copies into, with the surface
    /// id it was resolved under, for the layouts the submission leaves to be
    /// published. A texture only copied from comes back to the layout it was
    /// in, and is left out.
    pub(crate) fn textures_left_in_a_layout_to_publish(
        &self,
    ) -> Vec<(String, TextureRegistration)> {
        let mut named: Vec<ResourceIndex> = Vec::new();
        for access in self
            .list
            .passes()
            .iter()
            .flat_map(|pass| &pass.accesses)
            .filter(|access| access.usage != AccessUsage::TransferSource)
        {
            if !named.contains(&access.resource) {
                named.push(access.resource);
            }
        }
        named
            .into_iter()
            .filter(|index| {
                // What the engine holds for the node's lists alone is
                // published nowhere.
                !matches!(
                    self.list.resources().get(*index),
                    Some(DeclaredResource::Transient(_) | DeclaredResource::TemporalHistory(_))
                )
            })
            .filter_map(|index| match self.bound(index).ok()? {
                (surface_id, BoundResource::Texture(registration)) => {
                    Some((surface_id.clone(), registration.clone()))
                }
                _ => None,
            })
            .collect()
    }
}

/// What a lowered target holds when its pass starts.
pub(crate) enum LoweredTargetStart<V> {
    /// Every pixel starts at the value.
    ClearTo(V),
    /// Drawn over what it holds; cleared to `where_never_written` when nothing
    /// has written it yet, which holds no pixels to keep.
    Keep { where_never_written: V },
}

/// One attachment of a lowered raster pass: one mip level of one array layer.
pub(crate) struct LoweredTarget<V> {
    pub(crate) registration: TextureRegistration,
    pub(crate) mip_level: u32,
    pub(crate) array_layer: u32,
    pub(crate) start: LoweredTargetStart<V>,
}

/// A texture a lowered raster pass binds, in the layout its descriptor
/// requires.
pub(crate) struct LoweredBoundTexture {
    pub(crate) registration: TextureRegistration,
    pub(crate) required_layout: VulkanLayout,
    /// Whether the pass writes it, through a storage image.
    pub(crate) written: bool,
}

/// A storage buffer a lowered raster pass binds.
pub(crate) struct LoweredBoundStorageBuffer {
    pub(crate) buffer: crate::core::rhi::Buffer,
    /// Whether the pass may write it: whether its shaders do not declare it
    /// never written.
    pub(crate) written: bool,
}

impl LoweredBoundStorageBuffer {
    /// `buffer` as a raster pass binds it under `usage`: written where the
    /// usage writes it.
    pub(crate) fn of_the_access(buffer: &crate::core::rhi::Buffer, usage: AccessUsage) -> Self {
        Self {
            buffer: buffer.clone(),
            written: usage.writes(),
        }
    }
}

/// A raster pass lowered: its draw's bindings staged on a value of their own,
/// everything it barriers, and its attachments.
pub(crate) struct LoweredRasterPass {
    pub(crate) draw_bindings: StagedKernelBindings,
    pub(crate) bound_textures: Vec<LoweredBoundTexture>,
    pub(crate) bound_storage_buffers: Vec<LoweredBoundStorageBuffer>,
    /// The buffers its vertex input pulls vertices or indices from.
    pub(crate) geometry_buffers: Vec<crate::core::rhi::Buffer>,
    pub(crate) color_targets: Vec<LoweredTarget<[f32; 4]>>,
    pub(crate) depth_target: Option<LoweredTarget<f32>>,
    pub(crate) extent: (u32, u32),
    pub(crate) draw: OffscreenDraw,
}

/// One pass lowered, recorded by [`super::pass_recording::PassRecorder`].
pub(crate) enum LoweredPass {
    Raster(Box<LoweredRasterPass>),
    Compute(Box<LoweredComputePass>),
    Copy(ResolvedSurfaceCopy),
    MipChainFill(LoweredMipChainFill),
    Clear(LoweredClear),
}

/// One binding of a lowered compute pass, and whether the pass writes it.
pub(crate) struct LoweredComputeBinding {
    pub(crate) dispatch_binding: BatchedComputeKernelDispatchBinding,
    pub(crate) written: bool,
}

/// A compute pass lowered: its kernel, every binding it stages as it
/// records, its push constants and its workgroup counts.
pub(crate) struct LoweredComputePass {
    pub(crate) kernel: Arc<crate::vulkan::rhi::VulkanComputeKernel>,
    pub(crate) bindings: Vec<LoweredComputeBinding>,
    pub(crate) push_constants: Vec<u8>,
    pub(crate) group_count: [u32; 3],
}

/// A lowered pass with the name its declaration gave it, which a refusal
/// while it records says.
pub(crate) struct LoweredPassNamed {
    pub(crate) name: String,
    pub(crate) pass: LoweredPass,
}

impl LoweredPassNamed {
    /// `refusal`, prefixed by this pass's name where it has one.
    pub(crate) fn refusal_in_this_pass(&self, refusal: Error) -> Error {
        refused_in_the_pass_named(&self.name, refusal)
    }
}

/// `refusal`, prefixed by `name` where it is not empty.
fn refused_in_the_pass_named(name: &str, refusal: Error) -> Error {
    if name.is_empty() {
        refusal
    } else {
        Error::GpuError(format!("{name}: {refusal}"))
    }
}

impl LoweredPass {
    /// Whether the recording marks this pass's GPU time as its own: every
    /// pass but a clear, which the engine records ahead of the passes a list
    /// declares, its time counted in the pass after it.
    pub(crate) fn is_timed_on_its_own(&self) -> bool {
        !matches!(self, Self::Clear(_))
    }

    /// Every texture this pass names, bound, drawn into or copied, each of
    /// which learns the layout its image ends the recording in.
    pub(crate) fn texture_registrations(&self) -> Vec<&TextureRegistration> {
        match self {
            Self::Raster(raster) => raster
                .bound_textures
                .iter()
                .map(|bound| &bound.registration)
                .chain(
                    raster
                        .color_targets
                        .iter()
                        .map(|target| &target.registration),
                )
                .chain(
                    raster
                        .depth_target
                        .iter()
                        .map(|target| &target.registration),
                )
                .collect(),
            Self::Compute(compute) => compute
                .bindings
                .iter()
                .filter_map(|bound| {
                    bound
                        .dispatch_binding
                        .surface_bound_resource
                        .texture_and_required_layout()
                        .map(|(registration, _)| registration)
                })
                .collect(),
            Self::Copy(copy) => copy
                .source_texture()
                .into_iter()
                .chain(copy.destination_texture())
                .map(|(_, registration)| registration)
                .collect(),
            Self::MipChainFill(fill) => vec![&fill.registration],
            Self::Clear(clear) => vec![&clear.registration],
        }
    }

    /// The key of the kernel this pass runs and how many slots of its
    /// descriptor ring a batch may record it through; `None` for a copy.
    pub(crate) fn kernel_and_its_ring(&self) -> Option<(usize, u32)> {
        match self {
            Self::Raster(raster) => {
                let kernel = raster.draw_bindings.kernel();
                Some((kernel.handle as usize, kernel.descriptor_sets_in_flight()))
            }
            Self::Compute(compute) => {
                const _: () = assert!(
                    crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS > 0
                        && crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS <= u32::MAX as usize
                );
                Some((
                    compute.kernel.handle as usize,
                    crate::vulkan::rhi::COMPUTE_BATCH_DESCRIPTOR_SETS as u32,
                ))
            }
            Self::Copy(_) | Self::MipChainFill(_) | Self::Clear(_) => None,
        }
    }

    /// Whether this pass pulls vertices or indices from a geometry buffer.
    pub(crate) fn reads_geometry_buffers(&self) -> bool {
        matches!(self, Self::Raster(raster) if !raster.geometry_buffers.is_empty())
    }

    /// Every storage buffer this pass binds.
    pub(crate) fn storage_buffers_bound(&self) -> impl Iterator<Item = &crate::core::rhi::Buffer> {
        let (raster_bound, compute_bound): (
            &[LoweredBoundStorageBuffer],
            &[LoweredComputeBinding],
        ) = match self {
            Self::Raster(raster) => (&raster.bound_storage_buffers, &[]),
            Self::Compute(compute) => (&[], &compute.bindings),
            Self::Copy(_) | Self::MipChainFill(_) | Self::Clear(_) => (&[], &[]),
        };
        raster_bound
            .iter()
            .map(|bound| &bound.buffer)
            .chain(compute_bound.iter().filter_map(|bound| {
                match &bound.dispatch_binding.surface_bound_resource {
                    SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => Some(buffer),
                    SurfaceBoundKernelBindingResource::StorageImage(_)
                    | SurfaceBoundKernelBindingResource::SampledTexture(_) => None,
                }
            }))
    }

    /// Whether this pass binds a storage buffer another process may import.
    pub(crate) fn binds_a_storage_buffer_that_may_cross_a_process(&self) -> bool {
        self.storage_buffers_bound()
            .any(crate::core::rhi::Buffer::may_cross_a_process)
    }
}

impl GpuContext {
    /// Lower every pass of `bound`'s list against the resources it binds, in
    /// order; a refusal names the pass it came from.
    pub(crate) fn lower_the_pass_list(
        &self,
        bound: &PassListBoundForOneSubmission,
    ) -> Result<Vec<LoweredPassNamed>> {
        bound
            .list()
            .passes()
            .iter()
            .map(|pass| {
                self.lower_one_pass(bound, pass)
                    .map(|lowered| LoweredPassNamed {
                        name: pass.name.clone(),
                        pass: lowered,
                    })
                    .map_err(|refusal| refused_in_the_pass_named(&pass.name, refusal))
            })
            .collect()
    }

    fn lower_one_pass(
        &self,
        bound: &PassListBoundForOneSubmission,
        pass: &PassDeclaration,
    ) -> Result<LoweredPass> {
        refuse_one_image_written_under_two_resources(bound, &pass.accesses)?;
        match &pass.kind {
            PassKind::Raster(raster) => self
                .lower_a_raster_pass(bound, raster, &pass.accesses)
                .map(|lowered| LoweredPass::Raster(Box::new(lowered))),
            PassKind::Compute(compute) => lower_a_compute_pass(bound, compute, &pass.accesses)
                .map(|lowered| LoweredPass::Compute(Box::new(lowered))),
            PassKind::Copy => lower_a_copy(bound, &pass.accesses).map(LoweredPass::Copy),
            PassKind::MipChainFill => {
                lower_a_mip_chain_fill(bound, &pass.accesses).map(LoweredPass::MipChainFill)
            }
            PassKind::Clear(value) => {
                lower_a_clear(bound, *value, &pass.accesses).map(LoweredPass::Clear)
            }
        }
    }

    fn lower_a_raster_pass(
        &self,
        bound: &PassListBoundForOneSubmission,
        raster: &RasterPass,
        accesses: &[ResourceAccess],
    ) -> Result<LoweredRasterPass> {
        let BoundKernel::Graphics(kernel) = bound.kernel(&raster.kernel.kernel_id)? else {
            return Err(Error::GpuError(format!(
                "kernel {:?} is a compute kernel, which a raster pass cannot draw",
                raster.kernel.kernel_id
            )));
        };
        let depth_a_never_written_target_clears_to = kernel
            .depth_stencil()
            .depth_a_never_written_target_clears_to();
        let mut draw_bindings = kernel.begin_draw();
        let mut bound_textures = Vec::new();
        let mut bound_storage_buffers = Vec::new();
        let mut geometry_buffers = Vec::new();
        let mut depth_target = None;
        let mut color_targets_by_location: Vec<(u32, LoweredTarget<[f32; 4]>)> = Vec::new();
        for access in accesses {
            let (surface_id, resource) = bound.bound_of_the_access(access)?;
            match (access.usage, resource) {
                (
                    AccessUsage::SampledRead { binding, element },
                    BoundResource::Texture(registration),
                ) => {
                    draw_bindings.set_sampled_texture_element(
                        binding,
                        element,
                        registration.texture(),
                    )?;
                    bound_textures.push(LoweredBoundTexture {
                        registration: registration.clone(),
                        required_layout:
                            SurfaceBoundKernelBindingResource::SAMPLED_TEXTURE_REQUIRED_LAYOUT,
                        written: false,
                    });
                }
                (
                    AccessUsage::StorageImage { binding, .. },
                    BoundResource::Texture(registration),
                ) => {
                    draw_bindings.set_storage_image(binding, registration.texture())?;
                    bound_textures.push(LoweredBoundTexture {
                        registration: registration.clone(),
                        required_layout:
                            SurfaceBoundKernelBindingResource::STORAGE_IMAGE_REQUIRED_LAYOUT,
                        written: access.usage.writes(),
                    });
                }
                (
                    AccessUsage::StorageBuffer { binding, .. },
                    BoundResource::StorageBuffer(buffer),
                ) => {
                    draw_bindings.set_storage_buffer(binding, buffer)?;
                    bound_storage_buffers.push(LoweredBoundStorageBuffer::of_the_access(
                        buffer,
                        access.usage,
                    ));
                }
                (
                    AccessUsage::VertexBuffer {
                        binding,
                        byte_offset,
                    },
                    BoundResource::GeometryBuffer(buffer),
                ) => {
                    draw_bindings.set_vertex_buffer(binding, buffer, byte_offset)?;
                    geometry_buffers.push(buffer.clone());
                }
                (
                    AccessUsage::IndexBuffer {
                        byte_offset,
                        index_type,
                    },
                    BoundResource::GeometryBuffer(buffer),
                ) => {
                    draw_bindings.set_index_buffer(buffer, byte_offset, index_type)?;
                    geometry_buffers.push(buffer.clone());
                }
                (AccessUsage::ColorTarget { location }, BoundResource::Texture(registration)) => {
                    color_targets_by_location.push((
                        location,
                        lowered_target(
                            surface_id,
                            registration,
                            access,
                            [0.0; 4],
                            color_clear_value,
                        )?,
                    ));
                }
                (AccessUsage::DepthTarget, BoundResource::Texture(registration)) => {
                    depth_target = Some(lowered_target(
                        surface_id,
                        registration,
                        access,
                        depth_a_never_written_target_clears_to,
                        depth_clear_value,
                    )?);
                }
                (usage, _) => {
                    return Err(Error::GpuError(format!(
                        "{usage} names surface {surface_id:?}, which a raster pass cannot use so"
                    )));
                }
            }
        }
        color_targets_by_location.sort_by_key(|(location, _)| *location);
        let mut color_targets = Vec::with_capacity(color_targets_by_location.len());
        for (expected, (location, target)) in color_targets_by_location.into_iter().enumerate() {
            if location as usize != expected {
                return Err(Error::GpuError(format!(
                    "the pass's color targets skip location {expected}; its pipeline writes one \
                     target at each location from 0"
                )));
            }
            color_targets.push(target);
        }
        // A kernel that declares push constants must be given them even when
        // the payload is empty, so the size mismatch is refused rather than
        // the draw running against nothing.
        if kernel.push_constant_size() > 0 || !raster.push_constants.is_empty() {
            draw_bindings.set_push_constants(&raster.push_constants)?;
        }
        for uniform_buffer in &raster.uniform_buffers {
            draw_bindings
                .set_uniform_bytes(uniform_buffer.binding, uniform_buffer.bytes.clone())?;
        }
        Ok(LoweredRasterPass {
            draw_bindings,
            bound_textures,
            bound_storage_buffers,
            geometry_buffers,
            color_targets,
            depth_target,
            extent: raster.extent,
            draw: match raster.draw {
                RasterDraw::Draw(draw) => OffscreenDraw::Draw(draw),
                RasterDraw::DrawIndexed(draw) => OffscreenDraw::DrawIndexed(draw),
            },
        })
    }
}

/// The color `clear` holds; `None` for a depth.
fn color_clear_value(clear: ClearValue) -> Option<[f32; 4]> {
    match clear {
        ClearValue::Color(color) => Some(color),
        ClearValue::Depth(_) => None,
    }
}

/// The depth `clear` holds; `None` for a color.
fn depth_clear_value(clear: ClearValue) -> Option<f32> {
    match clear {
        ClearValue::Depth(depth) => Some(depth),
        ClearValue::Color(_) => None,
    }
}

/// The target `access` of `registration`, resolved for `surface_id`, names:
/// one mip level of one array layer, starting from its load op. A kept target
/// nothing has written is cleared to `where_never_written`. A target whose
/// contents do not matter is cleared too, which any start satisfies, and every
/// target is stored, which satisfies one whose contents nothing reads after.
fn lowered_target<V: Copy>(
    surface_id: &str,
    registration: &TextureRegistration,
    access: &ResourceAccess,
    where_never_written: V,
    value_of: impl Fn(ClearValue) -> Option<V>,
) -> Result<LoweredTarget<V>> {
    let subresources = &access.subresources;
    if subresources.mip_levels.len() != 1 || subresources.array_layers.len() != 1 {
        return Err(Error::GpuError(format!(
            "{} of surface {surface_id:?} names {subresources}; a target is one mip level of one \
             array layer",
            access.usage
        )));
    }
    let start = match access.load {
        Some(LoadOp::Clear(clear)) => {
            LoweredTargetStart::ClearTo(value_of(clear).ok_or_else(|| {
                Error::GpuError(format!(
                    "{} of surface {surface_id:?} is cleared to a value of another kind of target",
                    access.usage
                ))
            })?)
        }
        Some(LoadOp::Load) => LoweredTargetStart::Keep {
            where_never_written,
        },
        Some(LoadOp::DontCare) | None => LoweredTargetStart::ClearTo(where_never_written),
    };
    Ok(LoweredTarget {
        registration: registration.clone(),
        mip_level: subresources.mip_levels.start,
        array_layer: subresources.array_layers.start,
        start,
    })
}

/// The copy `accesses` name: one transfer source into one transfer
/// destination, measured and checked against each other.
fn lower_a_copy(
    bound: &PassListBoundForOneSubmission,
    accesses: &[ResourceAccess],
) -> Result<ResolvedSurfaceCopy> {
    let side = |usage: AccessUsage| -> Result<(String, ResolvedSurfaceBacking)> {
        let access = accesses
            .iter()
            .find(|access| access.usage == usage)
            .ok_or_else(|| Error::GpuError(format!("the copy names no {usage}")))?;
        let (surface_id, resource) = bound.bound_of_the_access(access)?;
        let backing = resource.as_a_surface_backing().ok_or_else(|| {
            Error::GpuError(format!(
                "surface {surface_id:?} is a geometry buffer, which no copy reads or writes"
            ))
        })?;
        Ok((surface_id.clone(), backing))
    };
    let (source_surface_id, source) = side(AccessUsage::TransferSource)?;
    let (destination_surface_id, destination) = side(AccessUsage::TransferDestination)?;
    ResolvedSurfaceCopy::between_resolved_backings(
        &source_surface_id,
        source,
        &destination_surface_id,
        destination,
    )
}

/// The compute pass `compute` declares with `accesses`, each access bound to
/// the resource its index names, its kernel the one its id is bound to.
/// Whatever the kernel refuses of a binding is refused as the pass records,
/// where its bindings are staged.
fn lower_a_compute_pass(
    bound: &PassListBoundForOneSubmission,
    compute: &ComputePass,
    accesses: &[ResourceAccess],
) -> Result<LoweredComputePass> {
    let BoundKernel::Compute(kernel) = bound.kernel(&compute.kernel.kernel_id)? else {
        return Err(Error::GpuError(format!(
            "kernel {:?} is a graphics kernel, which a compute pass cannot dispatch",
            compute.kernel.kernel_id
        )));
    };
    if let Some(fill) = compute.uniform_buffers.first() {
        return Err(Error::GpuError(format!(
            "the pass fills the uniform buffer at binding {} from its own bytes, which a \
             compute pass does not record yet; bind a uniform buffer the caller fills instead",
            fill.binding
        )));
    }
    let mut bindings = Vec::with_capacity(accesses.len());
    for access in accesses {
        let (surface_id, resource) = bound.bound_of_the_access(access)?;
        let (binding, surface_bound_resource) = match (access.usage, resource) {
            (AccessUsage::SampledRead { binding, .. }, BoundResource::Texture(registration)) => (
                binding,
                SurfaceBoundKernelBindingResource::SampledTexture(registration.clone()),
            ),
            (AccessUsage::StorageImage { binding, .. }, BoundResource::Texture(registration)) => (
                binding,
                SurfaceBoundKernelBindingResource::StorageImage(registration.clone()),
            ),
            (AccessUsage::StorageBuffer { binding, .. }, BoundResource::StorageBuffer(buffer)) => (
                binding,
                SurfaceBoundKernelBindingResource::StorageBuffer(buffer.clone()),
            ),
            (usage, _) => {
                return Err(Error::GpuError(format!(
                    "{usage} names {surface_id:?}, which a compute pass cannot use so"
                )));
            }
        };
        bindings.push(LoweredComputeBinding {
            dispatch_binding: BatchedComputeKernelDispatchBinding {
                binding,
                surface_bound_resource,
            },
            written: access.usage.writes(),
        });
    }
    Ok(LoweredComputePass {
        kernel: Arc::clone(kernel),
        bindings,
        push_constants: compute.push_constants.clone(),
        group_count: compute.group_count,
    })
}

/// Refuse a pass naming one image under two resources of its list where it
/// writes the image through either and the two name a subresource in
/// common: the declaration checks each resource's reads and writes apart, so
/// a pass sampling one resource while it writes the other would read the
/// texture it writes, in a layout neither access is in. Two storage-image
/// bindings of one image are let through: both hold it in the one general
/// layout, and which invocation's write a read sees is the shader's own, as
/// for one image bound at two storage bindings. Two passes naming one image
/// under two resources need no refusal: the recording tracks each image's
/// layout, whatever resource names it, and barriers every access.
///
/// A helper process's list never reaches this with such a pass: declaring
/// it, the escalate refuses a draw binding or targeting an image it draws
/// into, one image bound as two kinds in one run, and a copy whose two sides
/// are one image, each by comparing the images its surface ids resolve to.
/// What only this refusal catches is an in-process compute batch, which
/// declares a resource for each texture registration it binds, so two
/// registrations of one image bound in one dispatch, one of them written,
/// are compared nowhere else.
fn refuse_one_image_written_under_two_resources(
    bound: &PassListBoundForOneSubmission,
    accesses: &[ResourceAccess],
) -> Result<()> {
    let mut images_named: Vec<(&ResourceAccess, vulkanalia::vk::Image)> = Vec::new();
    for access in accesses {
        let (_, BoundResource::Texture(registration)) = bound.bound_of_the_access(access)? else {
            continue;
        };
        let Some(image) = registration.texture().vulkan_inner().image() else {
            continue;
        };
        if let Some((earlier, _)) = images_named.iter().find(|(earlier, earlier_image)| {
            *earlier_image == image
                && (earlier.resource, earlier.history) != (access.resource, access.history)
                && (earlier.usage.writes() || access.usage.writes())
                && !(matches!(earlier.usage, AccessUsage::StorageImage { .. })
                    && matches!(access.usage, AccessUsage::StorageImage { .. }))
                && earlier.subresources.overlaps(&access.subresources)
        }) {
            let named = |access: &ResourceAccess| {
                bound
                    .list()
                    .resources()
                    .name_of(access.resource)
                    .map_or_else(|| access.resource.to_string(), |name| format!("{name:?}"))
            };
            return Err(Error::GpuError(format!(
                "{} and {} are one texture, which the pass writes through one of them while it \
                 reads or writes it through the other",
                named(earlier),
                named(access)
            )));
        }
        images_named.push((access, image));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
