exec(open('~/worktrees/scratch/tat-1095/c3/apply1.py').read().split("RG=G+")[0])
B='core/compiler/compiler_ops/subprocess_escalate/surface_bound_kernel_binding.rs'
R(B,('''/// Barrier every bound input for the run: each texture into the layout its
/// descriptor requires, each storage buffer for the shader's reads and writes —
/// and publish the layout each texture landed in.''','''/// Barrier every bound input for the run: each texture into the layout its
/// descriptor requires, behind just what its registration was left as, each
/// storage buffer for the shader's reads and writes — and publish what the
/// run leaves each texture in.'''),
('''A run whose sampled
/// textures already sit in the right layout and that binds no storage image
/// and no buffer records nothing.''','''A run whose sampled
/// textures already sit in the right layout, visible to `consuming_stage`,
/// and that binds no storage image and no buffer records nothing.'''),
('''    let textures_to_barrier = bound_textures_a_run_must_barrier(bound_inputs);
''','''    let bound_textures = bound_textures_of_a_run(bound_inputs, consuming_stage);
    let barriers_of_the_textures = barriers_a_run_needs(&bound_textures);
'''),
('if textures_to_barrier.is_empty() &&','if barriers_of_the_textures.images.is_empty() &&'),
('''    let storage_images_transitioned: Vec<&TextureRegistration> = bound_inputs
        .iter()
        .filter_map(|binding| match &binding.surface_bound_resource {
            SurfaceBoundKernelBindingResource::StorageImage(registration) => Some(registration),
            SurfaceBoundKernelBindingResource::SampledTexture(_)
            | SurfaceBoundKernelBindingResource::StorageBuffer(_) => None,
        })
        .filter(|registration| {
            textures_to_barrier
                .iter()
                .any(|(barriered, _)| std::ptr::eq(*barriered, *registration))
        })
        .collect();''','''    let storage_images_transitioned: Vec<&TextureRegistration> = bound_textures
        .iter()
        .filter(|bound| bound.written && bound.barrier.is_some())
        .map(|bound| bound.registration)
        .collect();'''),
('''                    &textures_to_barrier,
''','''                    &barriers_of_the_textures,
'''),
('''                // hold two layout cells for the one image.
                for (registration, required_layout) in bound_inputs.iter().filter_map(|binding| {
                    binding.surface_bound_resource.texture_and_required_layout()
                }) {
                    registration.update_layout(required_layout);
                }''','''                // hold two notes of the one image.
                for bound in &bound_textures {
                    bound
                        .registration
                        .note_the_access_left(bound.left_by_the_run.into());
                }'''))
cut(B,'/// The bound textures a run barriers before it starts:','/// The `(surface id, registration)` pairs the post-dispatch','''/// One texture a run binds, with the barrier its image needs before the run
/// and the state the run leaves it in.
pub(super) struct BoundTextureOfARun<'binding> {
    pub(super) registration: &'binding TextureRegistration,
    /// Whether the run writes it, through a storage image.
    pub(super) written: bool,
    /// `None` where the image is already in its descriptor's layout with its
    /// last write visible to the run, and for every binding after the first
    /// of one image, which that one's barrier covers.
    pub(super) barrier: Option<BarrierNeeded>,
    left_by_the_run: SubresourceState,
}

/// Every texture `bound_inputs` bind, read and written in `consuming_stage`,
/// each image found as the registration that first names it was left.
pub(super) fn bound_textures_of_a_run<'binding>(
    bound_inputs: &'binding [ResolvedSurfaceBoundKernelBinding<'_>],
    consuming_stage: VulkanStage,
) -> Vec<BoundTextureOfARun<'binding>> {
    let mut bound_textures: Vec<BoundTextureOfARun<'binding>> = Vec::new();
    for binding in bound_inputs {
        let (registration, kind) = match &binding.surface_bound_resource {
            SurfaceBoundKernelBindingResource::SampledTexture(registration) => {
                (registration, GraphAccessKind::SampledRead)
            }
            SurfaceBoundKernelBindingResource::StorageImage(registration) => (
                registration,
                GraphAccessKind::StorageImage {
                    reads: true,
                    writes: true,
                },
            ),
            SurfaceBoundKernelBindingResource::StorageBuffer(_) => continue,
        };
        let image = registration.texture().vulkan_inner().image();
        // One texture bound at two slots is one image and one barrier: the
        // two agree on the layout, or the kind clash would have been refused
        // already.
        let earlier_of_the_image = bound_textures
            .iter()
            .find(|earlier| earlier.registration.texture().vulkan_inner().image() == image);
        let (barrier, left_by_the_run) = match earlier_of_the_image {
            Some(earlier) => (None, earlier.left_by_the_run),
            None => {
                let access = scope_of(kind, consuming_stage, true);
                let mut state = registration.access_left().state();
                let barrier = state.barrier_before(&access);
                state.after(&access, barrier.as_ref());
                (barrier, state)
            }
        };
        bound_textures.push(BoundTextureOfARun {
            registration,
            written: kind.writes(),
            barrier,
            left_by_the_run,
        });
    }
    bound_textures
}

/// The barriers `bound_textures` need, each over the whole of its image.
fn barriers_a_run_needs(bound_textures: &[BoundTextureOfARun<'_>]) -> BarrierBatch {
    use vulkanalia::vk::Handle as _;
    BarrierBatch {
        images: bound_textures
            .iter()
            .filter_map(|bound| {
                let barrier = bound.barrier.as_ref()?;
                let (old_layout, new_layout) = barrier.layouts?;
                let texture = bound.registration.texture().vulkan_inner();
                Some(ImageBarrierOfABatch {
                    image: texture.image()?.as_raw(),
                    aspect: ImageAspect::Color,
                    levels: 0..texture.mip_level_count(),
                    layers: 0..texture.array_layer_count(),
                    src: barrier.src,
                    dst: barrier.dst,
                    old_layout,
                    new_layout,
                })
            })
            .collect(),
        buffers: Vec::new(),
    }
}

/// Record the pre-run barriers: `barriers_of_the_textures`, and every bound
/// storage buffer.
///
/// Whatever wrote a buffer before the run is not this run's to know — a
/// transfer upload, another node, CUDA — so its source scope is the wide one.
fn record_bound_input_barriers(
    recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
    barriers_of_the_textures: &BarrierBatch,
    bound_storage_buffers: &[&Buffer],
    consuming_stage: VulkanStage,
) -> crate::core::error::Result<()> {
    use crate::vulkan::rhi::VulkanAccess;

    recorder
        .host_inner_mut()
        .record_barrier_batch(barriers_of_the_textures)?;
    // A buffer has no layout to compare, so it is barriered on every run: the
    // barrier is the memory dependency itself.
    for &buffer in bound_storage_buffers {
        recorder.record_buffer_barrier(
            buffer,
            VulkanStage::ALL_COMMANDS,
            consuming_stage,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
        )?;
    }
    Ok(())
}

''')
R(B,('use crate::core::context::{SurfaceBoundKernelBindingResource, TextureRegistration};','use crate::core::context::gpu_context::render_graph_compile::{\n    BarrierNeeded, GraphAccessKind, SubresourceState, scope_of,\n};\nuse crate::core::context::{SurfaceBoundKernelBindingResource, TextureRegistration};'),
 ('use crate::host_rhi::HostTextureExt as _;','use crate::host_rhi::HostTextureExt as _;\nuse crate::vulkan::rhi::{BarrierBatch, ImageAspect, ImageBarrierOfABatch, VulkanStage};'),
 ('consuming_stage: crate::vulkan::rhi::VulkanStage','consuming_stage: VulkanStage'))
R(G+'render_graph_compile/mod.rs',('use scope_of_an_access::scope_of;\npub(crate) use scope_of_an_access::{\n    AccessScope, GraphAccessKind, TargetLoad,','use scope_of_an_access::AccessScope;\npub(crate) use scope_of_an_access::{\n    GraphAccessKind, TargetLoad, scope_of,'))
R('vulkan/rhi/command_recording_and_sync/vulkan_pipeline_flags.rs',('    pub const VERTEX_INPUT: Self','''    /// Named only on a device whose ray tracing pipeline feature is on.
    pub const RAY_TRACING_SHADER: Self =
        Self(vk::PipelineStageFlags2::RAY_TRACING_SHADER_KHR.bits());
    pub const VERTEX_INPUT: Self'''))
R('core/compiler/compiler_ops/subprocess_escalate/ray_tracing/linux_and_macos.rs',('        VulkanStage::ALL_COMMANDS,\n        &bound_inputs,','        VulkanStage::RAY_TRACING_SHADER,\n        &bound_inputs,'))
t='core/compiler/compiler_ops/subprocess_escalate/graphics/tests/graphics_draw_rendering_and_synchronization_tests.rs'
R(t,('bound_textures_a_run_must_barrier,','bound_textures_of_a_run,'),
('''bound_textures_a_run_must_barrier(&bound_inputs)
        .into_iter()
        .map(|(_, required_layout)| required_layout)
        .collect();''','''bound_textures_of_a_run(
        &bound_inputs,
        crate::vulkan::rhi::VulkanStage::FRAGMENT_SHADER,
    )
    .into_iter()
    .filter_map(|bound| bound.barrier?.layouts)
    .map(|(_, required_layout)| required_layout)
    .collect();'''))
print('ok')
