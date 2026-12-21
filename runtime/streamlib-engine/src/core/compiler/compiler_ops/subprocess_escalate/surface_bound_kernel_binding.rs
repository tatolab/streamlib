// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Planning and resolving the surface-bound bindings a kernel invocation
//! names, shared by the compute, graphics and ray-tracing families.

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseKernelBinding, EscalateResponseTextureLayoutAfterTheRun,
};
use crate::core::context::surfaces_and_their_stores::texture_layouts_published_to_the_surface_store::publish_the_layouts_these_textures_rest_in;
use crate::core::context::{SurfaceBoundKernelBindingResource, TextureRegistration};
use crate::core::rhi::{Buffer, SurfaceBoundKernelBindingKind};
use crate::host_rhi::HostTextureExt as _;

/// Publish each bound surface's post-dispatch layout to the surface-share
/// service, so a cross-process consumer's checkout names the layout the
/// dispatch actually left the image in, and answer the layout each surface was
/// left in, for the run's reply, with the value `completion_value_of` says the
/// run signals on its completion timeline.
pub(super) fn publish_bound_surface_layouts_to_surface_share(
    surface_store: Option<crate::core::context::SurfaceStore>,
    bound_surfaces: &[(String, TextureRegistration)],
    completion_value_of: impl Fn(&TextureRegistration) -> Option<u64>,
) -> Vec<EscalateResponseTextureLayoutAfterTheRun> {
    publish_the_layouts_these_textures_rest_in(surface_store, bound_surfaces)
        .into_iter()
        .map(
            |(surface_id, image_layout, registration)| EscalateResponseTextureLayoutAfterTheRun {
                surface_id,
                image_layout: image_layout.0,
                timeline_value: completion_value_of(registration).map(|value| value.to_string()),
            },
        )
        .collect()
}

/// One binding a draw or a trace supplied, as the planner reads it — whichever
/// wire array it arrived in — named `name` and naming `target`: the surface
/// id a run resolves, or the place in a pass list's resources each tick of
/// the list resolves a surface for.
pub(super) struct SuppliedKernelBindingUnderPlanning<Name, Target> {
    pub(super) name: Name,
    pub(super) target: Target,
    pub(super) kind_wire_name: &'static str,
    /// The element of an array binding it fills; 0 for a binding of one
    /// resource.
    pub(super) element: u32,
}

/// One binding a kernel declares, as the planner reads it.
pub(super) struct DeclaredKernelBindingUnderPlanning<'a> {
    pub(super) binding_slot: u32,
    /// `None` on a binding reflection left unnamed, which nothing can resolve
    /// by name.
    pub(super) name: Option<&'a str>,
    pub(super) kind_wire_name: &'static str,
    /// `None` for a kind no surface can be named for — a uniform buffer, a
    /// trace's storage buffer, and the acceleration structure a trace resolves
    /// through its own registry.
    pub(super) surface_bound_kind: Option<SurfaceBoundKernelBindingKind>,
    /// How many resources the binding holds: 1, or the length of the array
    /// the shaders declare. A run supplies element 0 and any after it; an
    /// element it leaves out reads element 0's texture.
    pub(super) count: u32,
}

/// What one validated binding resolved to: the slot and element to write, the
/// kind to write it as, its name, and what it targets, as it was supplied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlannedSurfaceBoundKernelBinding<Name, Target> {
    pub(super) binding_slot: u32,
    pub(super) element: u32,
    pub(super) kind: SurfaceBoundKernelBindingKind,
    pub(super) name: Name,
    pub(super) target: Target,
}

/// One binding planned once over a pass list's resources, naming the
/// resource it binds by its place in the list, whose surface each tick of the
/// list resolves.
pub(super) type KernelBindingPlannedOverTheListsResources =
    PlannedSurfaceBoundKernelBinding<String, u32>;

/// One planned binding carried together with the resource it names.
///
/// The pair travels as one value rather than as two collections read at a
/// shared index: every step after resolution — the kind-clash check, the
/// pre-run barrier, the color-target check, the `set_*` calls — needs the plan
/// and the resource together, and a shared index is a desynchronization
/// waiting to be introduced. The kind is the resource's variant.
pub(super) struct ResolvedSurfaceBoundKernelBinding<'a> {
    pub(super) binding_slot: u32,
    pub(super) element: u32,
    pub(super) name: &'a str,
    pub(super) target_id: &'a str,
    pub(super) surface_bound_resource: SurfaceBoundKernelBindingResource,
}

/// Refuse one binding name, or one element of an array binding, supplied
/// twice in a single run's wire array.
///
/// Shared with the trace path, which runs this over the whole array before
/// splitting the acceleration structures out of it — the planner never sees
/// those, and one rule reads as one message wherever it fires. The names and
/// elements it saw come back, so a caller's missing-binding check does not walk
/// the array again.
pub(super) fn refuse_a_kernel_binding_name_supplied_twice<'a>(
    invocation_noun: &str,
    supplied: impl IntoIterator<Item = (&'a str, u32)>,
    declared_names: &[&str],
) -> crate::core::error::Result<std::collections::HashSet<(&'a str, u32)>> {
    let mut seen: std::collections::HashSet<(&str, u32)> = std::collections::HashSet::new();
    for (name, element) in supplied {
        if !seen.insert((name, element)) {
            let what = if element == 0 {
                format!("binding `{name}`")
            } else {
                format!("element {element} of binding `{name}`")
            };
            return Err(crate::core::error::Error::GpuError(format!(
                "{what} was supplied twice; this kernel declares {}, each supplied exactly once \
                 per {invocation_noun}",
                crate::core::rhi::quote_declared_shader_binding_names(declared_names)
            )));
        }
    }
    Ok(seen)
}

/// Match a draw's or a trace's supplied bindings against the kernel's declared
/// ones.
///
/// The graphics and ray-tracing twin of [`plan_supplied_compute_bindings`](crate::core::compiler::compiler_ops::subprocess_escalate::compute::linux_and_macos::plan_supplied_compute_bindings),
/// with the same rules: every failure raises before any resource is bound and
/// long before a submission, and every message names the kernel's own bindings.
/// Bindings do not persist on a kernel, so one run supplies all of them or
/// none. `invocation_noun` is what one run of this pipeline kind is called, so
/// the refusals read as the caller's op does.
pub(super) fn plan_supplied_surface_bound_kernel_bindings<Name: AsRef<str>, Target>(
    invocation_noun: &str,
    supplied: Vec<SuppliedKernelBindingUnderPlanning<Name, Target>>,
    declared: &[DeclaredKernelBindingUnderPlanning<'_>],
) -> crate::core::error::Result<Vec<PlannedSurfaceBoundKernelBinding<Name, Target>>> {
    use crate::core::error::Error;

    let declared_names: Vec<&str> = declared.iter().filter_map(|d| d.name).collect();
    // Built only when a refusal fires — this runs per frame, and the happy
    // path should not pay for the error text.
    let kernel_declares = || crate::core::rhi::quote_declared_shader_binding_names(&declared_names);

    let seen = refuse_a_kernel_binding_name_supplied_twice(
        invocation_noun,
        supplied
            .iter()
            .map(|entry| (entry.name.as_ref(), entry.element)),
        &declared_names,
    )?;

    for declaration in declared {
        let Some(name) = declaration.name else {
            continue;
        };
        // An array binding's elements past those supplied read element 0's
        // texture, so only element 0 is required.
        if !seen.contains(&(name, 0)) {
            return Err(Error::GpuError(format!(
                "binding `{name}` was not supplied; bindings do not persist between \
                 {invocation_noun}s, so every {invocation_noun} supplies all of {}",
                kernel_declares()
            )));
        }
    }

    let mut planned = Vec::with_capacity(supplied.len());
    for entry in supplied {
        let declaration = declared
            .iter()
            .find(|declaration| declaration.name == Some(entry.name.as_ref()))
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "binding `{}` is not one this kernel declares; it declares {}",
                    entry.name.as_ref(),
                    kernel_declares()
                ))
            })?;
        if declaration.kind_wire_name != entry.kind_wire_name {
            return Err(Error::GpuError(format!(
                "binding `{}` was supplied as {} but this kernel declares it {}",
                entry.name.as_ref(),
                entry.kind_wire_name,
                declaration.kind_wire_name
            )));
        }
        let kind = declaration.surface_bound_kind.ok_or_else(|| {
            Error::GpuError(format!(
                "binding `{}` is {}, which a {invocation_noun} cannot bind by surface id",
                entry.name.as_ref(),
                declaration.kind_wire_name
            ))
        })?;
        if entry.element >= declaration.count {
            return Err(Error::GpuError(format!(
                "binding `{}` holds {} resources, so it has no element {}",
                entry.name.as_ref(),
                declaration.count,
                entry.element
            )));
        }
        planned.push(PlannedSurfaceBoundKernelBinding {
            binding_slot: declaration.binding_slot,
            element: entry.element,
            kind,
            name: entry.name,
            target: entry.target,
        });
    }
    Ok(planned)
}

/// Resolve one surface id to the resource a binding of `kind` binds: a device
/// texture for the image kinds, a tensor storage buffer from the parent-wide
/// map for `storage_buffer`.
///
/// Shared by every family's resolver so a binding reads the same refusal
/// whichever op named it.
pub(super) fn resolve_surface_bound_kernel_binding_resource(
    host_gpu_context: &crate::core::context::GpuContext,
    kind: SurfaceBoundKernelBindingKind,
    binding_name: &str,
    surface_id: &str,
    textures_resolved: &mut TexturesResolvedOnce,
) -> crate::core::error::Result<SurfaceBoundKernelBindingResource> {
    use crate::core::error::Error;

    let mut resolve_texture = || {
        // Zero extent: a kernel binding names a surface the graph already has
        // as a device texture, which resolves from the same-process cache or
        // the surface-share service. The pixel-buffer fallback is the one path
        // that consults the extent, and it refuses a zero one — a pixel buffer
        // is not something a kernel can bind as an image.
        textures_resolved
            .resolve(host_gpu_context, surface_id)
            .map_err(|e| {
                Error::GpuError(format!(
                    "binding `{binding_name}` names surface {surface_id:?}, which this graph \
                 cannot resolve to a device texture: {e}"
                ))
            })
    };
    match kind {
        SurfaceBoundKernelBindingKind::StorageImage => {
            resolve_texture().map(SurfaceBoundKernelBindingResource::StorageImage)
        }
        SurfaceBoundKernelBindingKind::SampledTexture => {
            resolve_texture().map(SurfaceBoundKernelBindingResource::SampledTexture)
        }
        SurfaceBoundKernelBindingKind::StorageBuffer => {
            resolve_tensor_storage_buffer(host_gpu_context, binding_name, surface_id)
                .map(SurfaceBoundKernelBindingResource::StorageBuffer)
        }
    }
}

/// The textures one run has resolved, by pool slot, so a surface it names
/// twice is one registration and one image. A surface imported from another
/// process is a fresh image at each resolve; two images over one allocation
/// would hide from a recording that one pass wrote what a later pass reads,
/// and from the checks that refuse a pass reading its own target and one
/// texture named as two targets. A published frame id and its pool slot
/// (`<slot>#<generation>` and `<slot>`) are two spellings of one texture, so
/// they share an entry.
#[derive(Default)]
pub(super) struct TexturesResolvedOnce {
    by_pool_slot: std::collections::HashMap<String, TextureRegistration>,
}

impl TexturesResolvedOnce {
    /// The texture `surface_id` names, resolved the first time its pool slot
    /// is asked for and the same registration after. Every spelling is still
    /// checked for a retired generation, so a recycled frame id is refused
    /// even when the slot was resolved under another one.
    pub(super) fn resolve(
        &mut self,
        host_gpu_context: &crate::core::context::GpuContext,
        surface_id: &str,
    ) -> crate::core::error::Result<TextureRegistration> {
        let pool_slot = crate::core::rhi::pool_slot_key_of_surface_id(surface_id);
        if let Some(registration) = self.by_pool_slot.get(pool_slot) {
            host_gpu_context.refuse_a_retired_frame_id(surface_id)?;
            return Ok(registration.clone());
        }
        let registration =
            host_gpu_context.resolve_texture_registration_by_surface_id(surface_id, None, 0, 0)?;
        self.by_pool_slot
            .insert(pool_slot.to_string(), registration.clone());
        Ok(registration)
    }
}

/// The tensor storage buffer the parent-wide map holds under `surface_id`.
fn resolve_tensor_storage_buffer(
    host_gpu_context: &crate::core::context::GpuContext,
    binding_name: &str,
    surface_id: &str,
) -> crate::core::error::Result<crate::core::rhi::Buffer> {
    host_gpu_context
        .resolve_buffer_from_the_parent_wide_map_by_surface_id(surface_id)
        .map_err(|e| {
            crate::core::error::Error::GpuError(format!(
                "binding `{binding_name}` names surface {surface_id:?}, which this graph \
                 cannot resolve to a tensor storage buffer: {e}"
            ))
        })
}

/// Resolve every planned binding to the resource it names, keeping the two
/// together.
///
/// Each resource is a refcount on what its descriptor will point at — the
/// caller holds them across the submission, because dropping the last one
/// before the GPU has run frees the memory out from under it.
pub(super) fn resolve_planned_surface_bound_kernel_bindings<'a>(
    host_gpu_context: &crate::core::context::GpuContext,
    planned: Vec<PlannedSurfaceBoundKernelBinding<&'a str, &'a str>>,
    textures_resolved: &mut TexturesResolvedOnce,
) -> crate::core::error::Result<Vec<ResolvedSurfaceBoundKernelBinding<'a>>> {
    let mut resolved = Vec::with_capacity(planned.len());
    for binding in planned {
        let surface_bound_resource = resolve_surface_bound_kernel_binding_resource(
            host_gpu_context,
            binding.kind,
            binding.name,
            binding.target,
            textures_resolved,
        )?;
        resolved.push(ResolvedSurfaceBoundKernelBinding {
            binding_slot: binding.binding_slot,
            element: binding.element,
            name: binding.name,
            target_id: binding.target,
            surface_bound_resource,
        });
    }

    refuse_one_image_bound_as_two_kinds(
        "this run",
        &resolved
            .iter()
            .map(|binding| BoundSurfaceUnderKindClashCheck {
                name: binding.name,
                target_id: binding.target_id,
                surface_bound_resource: &binding.surface_bound_resource,
            })
            .collect::<Vec<_>>(),
    )?;
    Ok(resolved)
}

/// One resolved binding as the kind-clash check reads it.
pub(super) struct BoundSurfaceUnderKindClashCheck<'a> {
    pub(super) name: &'a str,
    pub(super) target_id: &'a str,
    pub(super) surface_bound_resource: &'a SurfaceBoundKernelBindingResource,
}

/// Refuse one image bound as two kinds in a single run. The descriptor
/// layouts are fixed and disagree — a combined image sampler is written
/// SHADER_READ_ONLY_OPTIMAL and a storage image GENERAL — so whatever layout
/// the texture is put in, one of the two descriptors is wrong.
///
/// Compared after resolution and on the image, not on the id the caller
/// wrote: a published frame id and its pool slot are two spellings of one
/// texture (`<slot>#<generation>` resolves through the same cache entry as
/// `<slot>`), so a string comparison would let the pair through to exactly the
/// run this refuses. `invocation_phrase` names the run as the refusal reads.
pub(super) fn refuse_one_image_bound_as_two_kinds(
    invocation_phrase: &str,
    bound_surfaces: &[BoundSurfaceUnderKindClashCheck<'_>],
) -> crate::core::error::Result<()> {
    for (index, binding) in bound_surfaces.iter().enumerate() {
        // A texture carrying no image is its own error, raised where the
        // descriptor would be written. Skipped rather than compared, because
        // two absent images are not one texture and refusing them here would
        // send the caller looking for a duplicate they did not write.
        let Some(image) = binding.surface_bound_resource.bound_image() else {
            continue;
        };
        let clashing = bound_surfaces[..index].iter().find(|prior| {
            prior.surface_bound_resource.kind() != binding.surface_bound_resource.kind()
                && prior.surface_bound_resource.bound_image() == Some(image)
        });
        if let Some(prior) = clashing {
            // Both ids, as the caller wrote them: a published frame id and its
            // pool slot are different strings for one texture, so naming only
            // one would leave the reader looking for a duplicate that is not
            // there on the page.
            return Err(crate::core::error::Error::GpuError(format!(
                "bindings `{}` (surface {:?}) and `{}` (surface {:?}) name one texture but as \
                 {:?} and {:?}; no image layout satisfies both descriptors, so \
                 {invocation_phrase} reads and writes different surfaces or binds one of them \
                 alone",
                prior.name,
                prior.target_id,
                binding.name,
                binding.target_id,
                prior.surface_bound_resource.kind(),
                binding.surface_bound_resource.kind()
            )));
        }
    }
    Ok(())
}

/// Barrier every bound input for the run: each texture into the layout its
/// descriptor requires, each storage buffer for the shader's reads and writes —
/// and publish the layout each texture landed in.
///
/// Neither `VulkanGraphicsKernel::offscreen_render` nor
/// `VulkanRayTracingKernel::trace_rays` barriers a bound input — the draw
/// path transitions its color targets and nothing else — so a surface
/// arriving in the wrong layout would be read or written through a
/// descriptor its layout does not satisfy, and its registration
/// would keep claiming a layout the run has left behind. A run whose sampled
/// textures already sit in the right layout and that binds no storage image
/// and no buffer records nothing. The recorder is the family's own, built on
/// first use, so a run creates no command pool or fence.
///
/// The barriers are submitted as a write of each storage image they
/// transition, under the lock every batch of passes submits under, signaling
/// the completion timeline each carries, and every layout is published before
/// those values are recorded, so a reader of the image waits for the barrier
/// as it does for the run's own write. A sampled texture's layout change is
/// not a write the run makes, and signals nothing.
pub(super) fn transition_bound_kernel_inputs_into_descriptor_layouts(
    host_gpu_context: &crate::core::context::GpuContext,
    input_transition_recorder_slot: &mut Option<crate::vulkan::rhi::RhiCommandRecorder>,
    recorder_label: &str,
    consuming_stage: crate::vulkan::rhi::VulkanStage,
    bound_inputs: &[ResolvedSurfaceBoundKernelBinding<'_>],
) -> crate::core::error::Result<()> {
    let textures_to_barrier = bound_textures_a_run_must_barrier(bound_inputs);
    let bound_storage_buffers: Vec<&Buffer> = bound_inputs
        .iter()
        .filter_map(|binding| binding.surface_bound_resource.storage_buffer())
        .collect();
    if textures_to_barrier.is_empty() && bound_storage_buffers.is_empty() {
        return Ok(());
    }

    let recorder = match input_transition_recorder_slot.as_mut() {
        Some(recorder) => recorder,
        None => input_transition_recorder_slot
            .insert(host_gpu_context.create_command_recorder(recorder_label)?),
    };
    let storage_images_transitioned: Vec<&TextureRegistration> = bound_inputs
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
        .collect();
    // Begun before the lock every batch submits under is taken: beginning
    // waits for the recorder's previous submission.
    recorder.begin()?;
    let ((), _completions) = host_gpu_context
        .submit_a_write_of_registered_textures(
            &storage_images_transitioned,
            |wait_and_signals| {
                record_bound_input_barriers(
                    recorder,
                    &textures_to_barrier,
                    &bound_storage_buffers,
                    consuming_stage,
                )?;
                recorder
                    .host_inner_mut()
                    .submit_waiting_and_signaling_timelines(
                        wait_and_signals.wait,
                        wait_and_signals.signals,
                    )
            },
            |()| {
                // Published for every binding, not just the ones that were
                // barriered: a cross-process import synthesizes a fresh
                // registration per resolve, so two slots naming one surface
                // hold two layout cells for the one image.
                for (registration, required_layout) in bound_inputs.iter().filter_map(|binding| {
                    binding.surface_bound_resource.texture_and_required_layout()
                }) {
                    registration.update_layout(required_layout);
                }
            },
        )
        .inspect_err(|_| recorder.abort_recording())?;
    recorder.wait_for_completion()
}

/// The bound textures a run barriers before it starts: each one not already in
/// the layout its descriptor requires, and every storage image, once per image.
pub(super) fn bound_textures_a_run_must_barrier<'binding>(
    bound_inputs: &'binding [ResolvedSurfaceBoundKernelBinding<'_>],
) -> Vec<(
    &'binding TextureRegistration,
    crate::core::rhi::VulkanLayout,
)> {
    let mut images_already_barriered = Vec::new();
    let mut textures_to_barrier = Vec::new();
    for binding in bound_inputs {
        let Some((registration, required_layout)) =
            binding.surface_bound_resource.texture_and_required_layout()
        else {
            continue;
        };
        // A storage image is written by the run, and nothing drains the device
        // between runs, so its barrier is what orders the write after the
        // image's earlier readers on the queue — even with no layout to change.
        let written_by_the_run = matches!(
            binding.surface_bound_resource,
            SurfaceBoundKernelBindingResource::StorageImage(_)
        );
        if registration.current_layout() == required_layout && !written_by_the_run {
            continue;
        }
        // One texture bound at two slots is one image and one barrier — a
        // second would name an oldLayout the first has already left, and the
        // two slots agree on the layout anyway or the kind clash would have
        // been refused already.
        let image = registration.texture().vulkan_inner().image();
        if images_already_barriered.contains(&image) {
            continue;
        }
        images_already_barriered.push(image);
        textures_to_barrier.push((registration, required_layout));
    }
    textures_to_barrier
}

/// Record the pre-run barriers: each texture from its tracked layout into the
/// one its descriptor requires, and every bound storage buffer.
///
/// Whatever wrote these surfaces before the run is not this run's to know — a
/// transfer upload, a camera, another node, CUDA — so the source scope is the
/// wide one every other entry-from-an-unknown-producer barrier in the engine
/// uses.
fn record_bound_input_barriers(
    recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
    textures_to_barrier: &[(&TextureRegistration, crate::core::rhi::VulkanLayout)],
    bound_storage_buffers: &[&Buffer],
    consuming_stage: crate::vulkan::rhi::VulkanStage,
) -> crate::core::error::Result<()> {
    use crate::vulkan::rhi::{VulkanAccess, VulkanStage};

    for (registration, required_layout) in textures_to_barrier {
        recorder.record_image_barrier(
            registration.texture(),
            registration.current_layout(),
            *required_layout,
            VulkanStage::ALL_COMMANDS,
            consuming_stage,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
        )?;
    }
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

/// The `(surface id, registration)` pairs the post-dispatch layout publish
/// consumes, from planner-resolved bindings — paired by construction, never
/// by a shared index. A storage buffer has no layout, so it publishes none.
pub(super) fn bound_surface_layout_publish_pairs(
    bound_inputs: &[ResolvedSurfaceBoundKernelBinding<'_>],
) -> Vec<(String, TextureRegistration)> {
    bound_inputs
        .iter()
        .filter_map(|binding| {
            binding
                .surface_bound_resource
                .texture_and_required_layout()
                .map(|(registration, _)| (binding.target_id.to_string(), registration.clone()))
        })
        .collect()
}

/// One reflected binding as a register response spells it.
///
/// Every binding a registered kernel holds came through reflection, which
/// refuses an unnamed one — an absent name here is a broken invariant, not a
/// case to skip over.
pub(super) fn reflected_kernel_binding_response(
    kernel_id: &str,
    binding_slot: u32,
    kind_wire_name: &str,
    name: Option<&str>,
) -> crate::core::error::Result<EscalateResponseKernelBinding> {
    Ok(EscalateResponseKernelBinding {
        kind: kind_wire_name.to_string(),
        name: name
            .ok_or_else(|| {
                crate::core::error::Error::GpuError(format!(
                    "kernel {kernel_id} holds an unnamed binding at slot {binding_slot}; \
                     reflection refuses these, so this kernel did not come through registration"
                ))
            })?
            .to_string(),
    })
}
