// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One draw of a pass list: resolved once, its kernel, bindings, geometry,
//! targets and values decided, and declared each tick into the raster pass
//! of that tick's list, over the surfaces the tick resolves.

use std::sync::Arc;

use super::super::clear_value_of_the_wire::clear_value_of_the_wire;
use super::super::handle_lifecycle::{
    EscalateHandleRegistry, GeometryRefillGeneration, HelperBuffersReadOrWritten,
};
use super::super::hex_encoded_wire_bytes::decode_hex;
use super::super::pass_lists::{
    DrawCountsForOneTick, DrawValuesForOneTick, PerFrameSlotsOfOneDraw,
    PerFrameUniformBufferOfOneDraw, PerFrameValueKind, PerFrameValueOfAPass,
    UniformBufferBytesForOneTick, WhatASelectorsPlaceTakes,
    refuse_a_push_constants_slot_on_a_kernel_declaring_none,
};
use super::super::surface_bound_kernel_binding::{
    DeclaredKernelBindingUnderPlanning, KernelBindingPlannedOverTheListsResources,
    PlannedSurfaceBoundKernelBinding, SuppliedKernelBindingUnderPlanning, TexturesResolvedOnce,
    plan_supplied_surface_bound_kernel_bindings, resolve_planned_surface_bound_kernel_bindings,
};
use super::geometry_buffers::{
    GeometryBoundForOneDraw, GeometryOfOneDrawNamed, resolve_and_check_the_geometry_of_one_draw,
};
use super::linux_and_macos::{graphics_binding_kind_to_wire, surface_bound_graphics_binding_kind};
use super::uniform_buffer_patched_at::{patched_at_checked, patched_for_one_tick};
use super::viewport_and_scissor_checked::why_a_viewport_and_scissor_are_refused;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDrawPass, EscalateRequestDrawPassDrawKind, EscalateRequestDrawPassIndexBuffer,
    EscalateRequestDrawPassSlots, EscalateRequestDrawPassUniformBuffer,
    EscalateRequestDrawPassVertexBuffer, EscalateRequestExtent, EscalateRequestPassTarget,
    EscalateRequestPerFrameUniformBuffer, EscalateRequestSelectorChooses,
    EscalateRequestTargetLoadOp, EscalateRequestTargetStoreOp,
};
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, DeclaredKernel, KernelInterface, LoadOp, PassDeclaration, PassKind,
    PassStages, RasterDraw, RasterPass, ResourceAccess, StorageAccess, StoreOp, SubresourceRange,
    UniformBufferFill, storage_access_of_a_graphics_binding,
};
use crate::core::context::{
    BoundKernel, BoundResource, PassListBoundForOneSubmission, SurfaceBoundKernelBindingResource,
};
use crate::core::error::{Error, Result};
use crate::core::rhi::{
    DrawCall, DrawIndexedCall, GraphicsBindingKind, GraphicsBindingSpec, ScissorRect,
    SurfaceBoundKernelBindingKind, Viewport,
};
use crate::host_rhi::HostTextureExt as _;

/// One draw of a list resolved once: its kernel, the plan of its bindings
/// over the list's resources, its kind and counts, its geometry as last
/// checked, the load and store op of each target, and its push constants and
/// uniform buffers decoded.
pub(in super::super) struct GraphicsDrawResolvedOnce {
    kernel_id: String,
    kernel: Arc<crate::vulkan::rhi::VulkanGraphicsKernel>,
    /// Whether `kernel` is the helper's own, over its own descriptor ring,
    /// rather than the one the cache shares among helpers.
    kernel_is_the_helpers_own: bool,
    declared_specs: Vec<GraphicsBindingSpec>,
    interface: Arc<KernelInterface>,
    bindings: Vec<KernelBindingPlannedOverTheListsResources>,
    vertex_buffers: Vec<EscalateRequestDrawPassVertexBuffer>,
    index_buffer: Option<EscalateRequestDrawPassIndexBuffer>,
    kind: EscalateRequestDrawPassDrawKind,
    counts: DrawCountsForOneTick,
    geometry_checked: GeometryChecked,
    color_targets: Vec<TargetResolvedOnce>,
    depth_target: Option<TargetResolvedOnce>,
    viewport: Option<Viewport>,
    scissor: Option<ScissorRect>,
    /// The width and height of the render area, which a program following
    /// its extent sets as it follows a new one.
    pub(in super::super) extent: (u32, u32),
    push_constants: Vec<u8>,
    uniform_buffers: Vec<UniformBufferFill>,
}

impl GraphicsDrawResolvedOnce {
    /// Draw through the helper's own kernel from now on where the helper has
    /// registered the draw's kernel since the draw was resolved. Both are over
    /// one pipeline, so nothing else resolved for the draw changes.
    pub(in super::super) fn draw_through_the_helpers_own_kernel_once_registered(
        &mut self,
        registry: &EscalateHandleRegistry,
    ) {
        if !self.kernel_is_the_helpers_own
            && let Some(own) = registry.the_helpers_own_graphics_kernel(&self.kernel_id)
        {
            self.kernel = own;
            self.kernel_is_the_helpers_own = true;
        }
    }

    /// The values of this draw `slots` takes per frame, each uniform buffer
    /// by the binding the shaders declare it at; refused for push constants
    /// where the kernel declares none, for a uniform buffer the kernel does
    /// not declare or named twice, and for a viewport and scissor the draw
    /// does not declare both of, or declares as
    /// [`why_a_viewport_and_scissor_are_refused`] refuses them.
    pub(in super::super) fn per_frame_slots_of(
        &self,
        slots: EscalateRequestDrawPassSlots,
    ) -> Result<PerFrameSlotsOfOneDraw> {
        let EscalateRequestDrawPassSlots {
            push_constants,
            uniform_buffers,
            draw_counts,
            viewport_scissor,
        } = slots;
        if viewport_scissor.is_some() {
            let (Some(viewport), Some(scissor)) = (&self.viewport, &self.scissor) else {
                return Err(Error::GpuError(
                    "a per-frame slot names the viewport and scissor of a draw that does not \
                     name both; only a draw whose render area is fixed names them"
                        .to_string(),
                ));
            };
            if let Some(why) =
                why_a_viewport_and_scissor_are_refused(viewport, scissor, self.extent)
            {
                return Err(Error::GpuError(format!(
                    "the draw's per-frame viewport and scissor are declared as {viewport:?} and \
                     {scissor:?}: {why}"
                )));
            }
        }
        refuse_a_push_constants_slot_on_a_kernel_declaring_none(
            push_constants,
            self.kernel.push_constant_size(),
            &self.kernel_id,
        )?;
        let declared = uniform_buffers_declared(&self.declared_specs);
        let mut uniform_buffers_taken = Vec::with_capacity(uniform_buffers.len());
        for (
            index,
            EscalateRequestPerFrameUniformBuffer {
                name,
                per_frame_value_number,
                patched_at_offsets,
            },
        ) in uniform_buffers.iter().enumerate()
        {
            let Some(&(_, binding)) = declared.iter().find(|(declared, _)| declared == name) else {
                return Err(refusal_of_an_undeclared_uniform_buffer(
                    &format!("the per-frame slot of uniform buffer `{name}`"),
                    &self.declared_specs,
                ));
            };
            if uniform_buffers[..index]
                .iter()
                .any(|earlier| earlier.name == *name)
            {
                return Err(Error::GpuError(format!(
                    "uniform buffer `{name}` has two per-frame slots; a draw names each once"
                )));
            }
            let patched_at_offsets = patched_at_offsets
                .as_ref()
                .map(|patched_at_offsets| {
                    patched_at_checked(
                        name,
                        self.declared_uniform_buffer_bytes(binding) as usize,
                        patched_at_offsets,
                    )
                })
                .transpose()?;
            uniform_buffers_taken.push(PerFrameUniformBufferOfOneDraw {
                binding,
                per_frame_value_number: *per_frame_value_number,
                patched_at_offsets,
            });
        }
        Ok(PerFrameSlotsOfOneDraw {
            push_constants,
            uniform_buffers: uniform_buffers_taken,
            draw_counts,
            viewport_scissor,
        })
    }

    /// Each value `slots` takes per frame, in the order a delta's arena lays
    /// them out, with its bytes: the push constants the kernel declares, each
    /// uniform buffer as many as it was resolved with, the draw counts, and
    /// the viewport and scissor.
    pub(in super::super) fn per_frame_values_of(
        &self,
        slots: &PerFrameSlotsOfOneDraw,
    ) -> Vec<PerFrameValueOfAPass> {
        let mut values: Vec<PerFrameValueOfAPass> = PerFrameValueKind::push_constants(
            slots.push_constants,
            self.kernel.push_constant_size(),
        )
        .into_iter()
        .collect();
        for PerFrameUniformBufferOfOneDraw {
            binding,
            per_frame_value_number,
            patched_at_offsets,
        } in &slots.uniform_buffers
        {
            let name = self
                .declared_specs
                .iter()
                .find(|spec| spec.binding == *binding)
                .and_then(|spec| spec.name.as_deref())
                .unwrap_or_default()
                .to_string();
            let size = match patched_at_offsets {
                Some(patched_at_offsets) => patched_at_offsets.bytes,
                None => self.declared_uniform_buffer_bytes(*binding),
            };
            values.push(PerFrameValueOfAPass {
                per_frame_value_number: *per_frame_value_number,
                kind: PerFrameValueKind::UniformBuffer {
                    name,
                    binding: *binding,
                    patched_at_offsets: patched_at_offsets
                        .as_ref()
                        .map(|patched_at_offsets| Arc::clone(&patched_at_offsets.offsets)),
                },
                size,
            });
        }
        values.extend(PerFrameValueKind::DrawCounts.fixed(slots.draw_counts));
        values.extend(PerFrameValueKind::ViewportScissor.fixed(slots.viewport_scissor));
        values
    }

    /// The bytes the uniform buffer at `binding` was declared with; none for
    /// a binding the draw declares no uniform buffer at.
    fn declared_uniform_buffer_bytes(&self, binding: u32) -> u32 {
        self.uniform_buffers
            .iter()
            .find(|fill| fill.binding == binding)
            .map_or(0, |fill| {
                u32::try_from(fill.bytes.len()).unwrap_or(u32::MAX)
            })
    }

    /// Each binding of this draw, planned over the list's resources.
    pub(in super::super) fn bindings_planned(
        &self,
    ) -> &[KernelBindingPlannedOverTheListsResources] {
        &self.bindings
    }

    /// What the binding or target `chooses` names takes; `None` where the
    /// draw holds none such.
    pub(in super::super) fn what_a_selector_s_place_takes(
        &self,
        chooses: &EscalateRequestSelectorChooses,
    ) -> Option<WhatASelectorsPlaceTakes> {
        let attachment_formats = self.kernel.attachment_formats();
        chooses.place_it_chooses_among(
            self.bindings.iter().map(|plan| {
                (
                    plan.name.as_str(),
                    plan.element,
                    what_a_binding_of_the_kind_takes(plan.kind),
                )
            }),
            attachment_formats
                .color
                .iter()
                .zip(&self.color_targets)
                .map(|(format, _)| WhatASelectorsPlaceTakes::ColorTarget(*format)),
            self.depth_target
                .as_ref()
                .map(|_| WhatASelectorsPlaceTakes::DepthTarget(attachment_formats.depth)),
        )
    }

    /// The place in the list's resources the binding or target `chooses`
    /// names reads, as
    /// [`EscalateRequestSelectorChooses::place_it_chooses_among`] finds it;
    /// `None` where the draw holds none such.
    pub(in super::super) fn place_a_selector_chooses(
        &mut self,
        chooses: &EscalateRequestSelectorChooses,
    ) -> Option<&mut u32> {
        chooses.place_it_chooses_among(
            self.bindings
                .iter_mut()
                .map(|plan| (plan.name.as_str(), plan.element, &mut plan.target)),
            self.color_targets
                .iter_mut()
                .map(|target| &mut target.resource),
            self.depth_target
                .as_mut()
                .map(|target| &mut target.resource),
        )
    }
}

/// What a binding of `kind` takes.
pub(in super::super) fn what_a_binding_of_the_kind_takes(
    kind: SurfaceBoundKernelBindingKind,
) -> WhatASelectorsPlaceTakes {
    match kind {
        SurfaceBoundKernelBindingKind::SampledTexture => WhatASelectorsPlaceTakes::SampledTexture,
        SurfaceBoundKernelBindingKind::StorageImage => WhatASelectorsPlaceTakes::StorageImage,
        SurfaceBoundKernelBindingKind::StorageBuffer => WhatASelectorsPlaceTakes::StorageBuffer,
    }
}

/// The geometry of a draw as last checked: resolved and checked against the
/// kernel's vertex input, reading by `counts`, while the helper's geometry
/// buffers were in `under_refill_generation`. A tick reading by those counts
/// in that generation draws it as it is; any other checks it again.
struct GeometryChecked {
    geometry: GeometryBoundForOneDraw,
    under_refill_generation: GeometryRefillGeneration,
    counts: DrawCountsForOneTick,
}

/// One target of a draw resolved once: the resource it renders into, by its
/// place in the list, the level and layer it renders into, and what it loads
/// and stores.
struct TargetResolvedOnce {
    resource: u32,
    mip_level: u32,
    array_layer: u32,
    load: LoadOp,
    store: StoreOp,
}

/// The bytes of each uniform buffer `kernel` declares, from `supplied`: one
/// for each, named as the shaders name it, at least the bytes they lay it out
/// over, and none the shaders do not declare.
fn uniform_buffers_of_one_draw(
    kernel: &crate::vulkan::rhi::VulkanGraphicsKernel,
    declared_specs: &[GraphicsBindingSpec],
    supplied: &[EscalateRequestDrawPassUniformBuffer],
) -> Result<Vec<UniformBufferFill>> {
    let declared: Vec<(&str, u32)> = uniform_buffers_declared(declared_specs);
    for (index, uniform_buffer) in supplied.iter().enumerate() {
        if !declared
            .iter()
            .any(|(name, _)| *name == uniform_buffer.name)
        {
            return Err(refusal_of_an_undeclared_uniform_buffer(
                &format!("uniform buffer `{}`", uniform_buffer.name),
                declared_specs,
            ));
        }
        if supplied[..index]
            .iter()
            .any(|earlier| earlier.name == uniform_buffer.name)
        {
            return Err(Error::GpuError(format!(
                "uniform buffer `{}` was filled twice; a draw fills each once",
                uniform_buffer.name
            )));
        }
    }
    declared
        .iter()
        .map(|&(name, binding)| {
            let supplied = supplied.iter().find(|uniform_buffer| uniform_buffer.name == name).ok_or_else(|| {
                Error::GpuError(format!(
                    "uniform buffer `{name}` was not filled; it does not persist between draws, \
                     so every draw supplies its bytes"
                ))
            })?;
            let bytes = decode_hex(&supplied.bytes_hex)
                .map_err(|refusal| Error::GpuError(format!("uniform buffer `{name}` bytes_hex decode: {refusal}")))?;
            kernel.refuse_a_short_uniform_fill(binding, bytes.len())?;
            Ok(UniformBufferFill { binding, bytes })
        })
        .collect()
}

/// The refusal of `supplied`, a uniform buffer a draw names, which the kernel
/// declaring `declared_specs` does not declare, naming those it does.
fn refusal_of_an_undeclared_uniform_buffer(
    supplied: &str,
    declared_specs: &[GraphicsBindingSpec],
) -> Error {
    let declared: Vec<&str> = uniform_buffers_declared(declared_specs)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    Error::GpuError(format!(
        "{supplied} is not one this kernel declares; it declares {}",
        crate::core::rhi::quote_declared_shader_binding_names(&declared)
    ))
}

/// The name and binding of each uniform buffer `declared_specs` declares.
fn uniform_buffers_declared(declared_specs: &[GraphicsBindingSpec]) -> Vec<(&str, u32)> {
    declared_specs
        .iter()
        .filter(|spec| spec.kind == GraphicsBindingKind::UniformBuffer)
        .filter_map(|spec| Some((spec.name.as_deref()?, spec.binding)))
        .collect()
}

/// The pipeline stages a graphics binding's stage flags name.
fn pass_stages_of(stages: crate::core::rhi::GraphicsShaderStageFlags) -> PassStages {
    use crate::core::rhi::GraphicsShaderStageFlags;
    let mut pass_stages = PassStages::NONE;
    if stages.contains(GraphicsShaderStageFlags::VERTEX) {
        pass_stages = pass_stages | PassStages::VERTEX_SHADER;
    }
    if stages.contains(GraphicsShaderStageFlags::FRAGMENT) {
        pass_stages = pass_stages | PassStages::FRAGMENT_SHADER;
    }
    pass_stages
}

/// Every mip level of every layer a draw renders into of `texture`, which a
/// sampled read reads and a whole-texture clear writes.
pub(in super::super) fn every_subresource_of(
    texture: &crate::core::rhi::Texture,
) -> SubresourceRange {
    SubresourceRange {
        mip_levels: 0..texture.mip_level_count(),
        array_layers: 0..texture.shape().drawable_layer_count(),
    }
}

/// Resolve one draw of a list once: its kernel looked up, every named
/// binding planned against the shaders' own over the list's resources, its
/// geometry resolved and checked against the kernel's vertex input under the
/// refill generation of `geometry_buffers`, each target's level, layer, load
/// and store op read, and its push constants and uniform buffers decoded,
/// rendering over `render_area`, the extent its render area's rule comes to.
/// Every place in the list it names is in the list, which the list checked.
/// `surface_id_the_helper_names` answers the surface id of a resource the
/// helper names by id, refused for a texture the engine holds; geometry
/// buffers are the helper's own.
pub(in super::super) fn resolve_one_graphics_draw<'list>(
    host_gpu_context: &crate::core::context::GpuContext,
    registry: &EscalateHandleRegistry,
    geometry_buffers: &mut HelperBuffersReadOrWritten,
    request: EscalateRequestDrawPass,
    render_area: EscalateRequestExtent,
    surface_id_the_helper_names: &dyn Fn(u32) -> Result<&'list str>,
) -> Result<GraphicsDrawResolvedOnce> {
    let EscalateRequestDrawPass {
        name: _,
        kernel_id,
        bindings,
        color_targets,
        depth_target,
        vertex_buffers,
        index_buffer,
        draw,
        render_area: _,
        push_constants_hex,
        uniform_buffers,
        scissor,
        viewport,
        enable_bit: _,
        slots: _,
    } = request;
    let push_constants = decode_hex(&push_constants_hex)
        .map_err(|refusal| Error::GpuError(format!("push_constants_hex decode: {refusal}")))?;
    let kernel = registry
        .graphics_kernel_the_helper_draws(host_gpu_context, &kernel_id)
        .ok_or_else(|| Error::GpuError(format!("no kernel registered under id {kernel_id:?}")))?;
    let declared_specs = kernel.bindings();
    let uniform_buffers = uniform_buffers_of_one_draw(&kernel, &declared_specs, &uniform_buffers)?;
    // A uniform buffer is filled from the draw's own bytes, so the surface
    // planner neither asks for one nor resolves one.
    let declared: Vec<DeclaredKernelBindingUnderPlanning<'_>> = declared_specs
        .iter()
        .filter(|spec| spec.kind != GraphicsBindingKind::UniformBuffer)
        .map(|spec| DeclaredKernelBindingUnderPlanning {
            binding_slot: spec.binding,
            name: spec.name.as_deref(),
            kind_wire_name: graphics_binding_kind_to_wire(spec.kind).wire_name(),
            surface_bound_kind: surface_bound_graphics_binding_kind(spec.kind),
            count: spec.count,
        })
        .collect();
    let supplied = bindings
        .into_iter()
        .map(|wire| SuppliedKernelBindingUnderPlanning {
            kind_wire_name: wire.kind.wire_name(),
            name: wire.name,
            target: wire.resource,
            element: wire.element,
        })
        .collect();
    let bindings = plan_supplied_surface_bound_kernel_bindings("draw", supplied, &declared)?;
    let counts = DrawCountsForOneTick::from(&draw);
    let kind = draw.kind;
    let under_refill_generation = geometry_buffers.refill_generation();
    let geometry = resolve_and_check_the_geometry_of_one_draw(
        registry,
        geometry_buffers.index_bytes_kept_on_the_host(),
        kernel.vertex_input(),
        GeometryOfOneDrawNamed {
            vertex_buffers: &vertex_buffers,
            index_buffer: index_buffer.as_ref(),
            kind: &kind,
            counts,
        },
        surface_id_the_helper_names,
    )?;

    let every_target = color_targets
        .iter()
        .enumerate()
        .map(|(index, target)| (format!("color target {index}"), target))
        .chain(
            depth_target
                .iter()
                .map(|target| ("the depth target".to_string(), target)),
        );
    for (role, target) in every_target {
        for (field, value) in [
            ("mip_level", target.mip_level),
            ("array_layer", target.array_layer),
        ] {
            if value == u32::MAX {
                return Err(Error::GpuError(format!(
                    "{role} names {field} {value}, which no texture holds"
                )));
            }
        }
    }
    let mut color_targets_resolved = Vec::with_capacity(color_targets.len());
    for (index, target) in color_targets.iter().enumerate() {
        let load = target_load_op(
            target,
            &format!("color target {index}"),
            ClearValue::Color([0.0; 4]),
        )?;
        color_targets_resolved.push(target_resolved_once(target, load));
    }
    let depth_target = depth_target
        .as_ref()
        .map(|target| {
            // Cleared, where the draw names no depth, to the depth the
            // kernel's own test lets every first fragment pass against; a
            // kernel with no test refuses the target as it records.
            let clear_depth = kernel
                .depth_stencil()
                .depth_a_never_written_target_clears_to();
            let load = target_load_op(target, "the depth target", ClearValue::Depth(clear_depth))?;
            Ok::<_, Error>(target_resolved_once(target, load))
        })
        .transpose()?;

    let viewport = viewport.map(|viewport| Viewport {
        x: viewport.x,
        y: viewport.y,
        width: viewport.width,
        height: viewport.height,
        min_depth: viewport.min_depth,
        max_depth: viewport.max_depth,
    });
    let scissor = scissor.map(|scissor| ScissorRect {
        x: scissor.x,
        y: scissor.y,
        width: scissor.width,
        height: scissor.height,
    });
    let interface = Arc::new(KernelInterface::of_graphics_kernel_bindings(
        &declared_specs,
    ));
    Ok(GraphicsDrawResolvedOnce {
        kernel_is_the_helpers_own: registry
            .the_helpers_own_graphics_kernel(&kernel_id)
            .is_some_and(|own| Arc::ptr_eq(&own, &kernel)),
        kernel_id,
        kernel,
        declared_specs,
        interface,
        bindings,
        vertex_buffers,
        index_buffer,
        kind,
        counts,
        geometry_checked: GeometryChecked {
            geometry,
            under_refill_generation,
            counts,
        },
        color_targets: color_targets_resolved,
        depth_target,
        viewport,
        scissor,
        extent: (render_area.width, render_area.height),
        push_constants,
        uniform_buffers,
    })
}

/// `target`, which renders into the list's resource it names, resolved once
/// with its load op `load`.
fn target_resolved_once(target: &EscalateRequestPassTarget, load: LoadOp) -> TargetResolvedOnce {
    TargetResolvedOnce {
        resource: target.resource,
        mip_level: target.mip_level,
        array_layer: target.array_layer,
        load,
        store: target_store_op(target),
    }
}

/// The uniform buffers `resolved` runs with for one tick: each it was
/// resolved with, or the one of `values` at its binding in its place, each
/// copied once; refused for a binding the kernel declares no uniform buffer
/// at, for one filled twice, and for bytes short of the layout the shaders
/// declare.
fn uniform_buffers_for_one_tick(
    resolved: &GraphicsDrawResolvedOnce,
    values: &[UniformBufferBytesForOneTick<'_>],
) -> Result<Vec<UniformBufferFill>> {
    for (index, value) in values.iter().enumerate() {
        if values[..index]
            .iter()
            .any(|earlier| earlier.binding == value.binding)
        {
            return Err(Error::GpuError(format!(
                "the uniform buffer at binding {} was filled twice; a tick fills each once",
                value.binding
            )));
        }
        if !resolved
            .uniform_buffers
            .iter()
            .any(|fill| fill.binding == value.binding)
        {
            return Err(refusal_of_an_undeclared_uniform_buffer(
                &format!("the uniform buffer at binding {}", value.binding),
                &resolved.declared_specs,
            ));
        }
        if value.patched_at_offsets.is_none() {
            resolved
                .kernel
                .refuse_a_short_uniform_fill(value.binding, value.bytes.len())?;
        }
    }
    resolved
        .uniform_buffers
        .iter()
        .map(|fill| {
            values
                .iter()
                .find(|value| value.binding == fill.binding)
                .map_or_else(
                    || Ok(fill.clone()),
                    |value| {
                        let bytes = match &value.patched_at_offsets {
                            None => value.bytes.to_vec(),
                            Some(patched_at_offsets) => {
                                patched_for_one_tick(&fill.bytes, value.bytes, patched_at_offsets)
                                    .ok_or_else(|| {
                                    Error::GpuError(format!(
                                        "the value patched into the uniform buffer at binding {} \
                                     ends past its declared bytes",
                                        value.binding
                                    ))
                                })?
                            }
                        };
                        Ok(UniformBufferFill {
                            binding: value.binding,
                            bytes,
                        })
                    },
                )
        })
        .collect()
}

/// Check the geometry of `resolved` again for one tick reading by `counts`,
/// unless it was last checked reading by them while the helper's geometry
/// buffers were in the refill generation they are in, and keep what the
/// check found for the ticks after.
fn check_the_geometry_for_one_tick<'list>(
    resolved: &mut GraphicsDrawResolvedOnce,
    registry: &EscalateHandleRegistry,
    geometry_buffers: &mut HelperBuffersReadOrWritten,
    counts: DrawCountsForOneTick,
    surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
) -> Result<()> {
    let refill_generation = geometry_buffers.refill_generation();
    let checked = &resolved.geometry_checked;
    if checked.under_refill_generation == refill_generation && checked.counts == counts {
        return Ok(());
    }
    let geometry = resolve_and_check_the_geometry_of_one_draw(
        registry,
        geometry_buffers.index_bytes_kept_on_the_host(),
        resolved.kernel.vertex_input(),
        GeometryOfOneDrawNamed {
            vertex_buffers: &resolved.vertex_buffers,
            index_buffer: resolved.index_buffer.as_ref(),
            kind: &resolved.kind,
            counts,
        },
        surface_id_of,
    )?;
    resolved.geometry_checked = GeometryChecked {
        geometry,
        under_refill_generation: refill_generation,
        counts,
    };
    Ok(())
}

/// Declare `resolved` for one tick as the raster pass `name` of `bound`'s
/// list, with `values` in place of those it was resolved with: every
/// binding and target resolved to the surface `surface_id_of` names for its
/// resource this tick, each bound in the list's table, and its geometry
/// checked again where a refill or a release of the helper's geometry
/// buffers, or this tick's draw counts, may have moved it out of bounds; a
/// resource `surface_id_of` refuses is refused as it refuses it. Textures
/// resolve through `textures_resolved`, shared by the whole list, so a
/// surface two draws name is one image the recording can track.
///
/// Nothing is staged on the kernel here: each draw stages its own bindings
/// as the list is lowered.
pub(in super::super) fn declare_one_graphics_draw_for_a_tick<'list>(
    host_gpu_context: &crate::core::context::GpuContext,
    registry: &EscalateHandleRegistry,
    geometry_buffers: &mut HelperBuffersReadOrWritten,
    resolved: &mut GraphicsDrawResolvedOnce,
    values: Option<&DrawValuesForOneTick<'_>>,
    surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> Result<PassDeclaration> {
    let counts = values
        .and_then(|values| values.draw_counts)
        .unwrap_or(resolved.counts);
    check_the_geometry_for_one_tick(resolved, registry, geometry_buffers, counts, surface_id_of)?;
    let resolved = &*resolved;
    let geometry = &resolved.geometry_checked.geometry;
    let kernel = &resolved.kernel;
    let bound_kernel_id = bound.bind_the_kernel(
        &resolved.kernel_id,
        BoundKernel::Graphics(Arc::clone(kernel)),
    );
    let push_constants = values
        .and_then(|values| values.push_constants)
        .map_or_else(|| resolved.push_constants.clone(), <[u8]>::to_vec);
    let uniform_buffers = match values {
        Some(values) => uniform_buffers_for_one_tick(resolved, &values.uniform_buffers)?,
        None => resolved.uniform_buffers.clone(),
    };
    let planned = resolved
        .bindings
        .iter()
        .map(|plan| {
            Ok(PlannedSurfaceBoundKernelBinding {
                binding_slot: plan.binding_slot,
                element: plan.element,
                kind: plan.kind,
                name: plan.name.as_str(),
                target: surface_id_of(plan.target)?,
            })
        })
        .collect::<Result<_>>()?;
    let bound_inputs = resolve_planned_surface_bound_kernel_bindings(
        host_gpu_context,
        planned,
        textures_resolved,
    )?;

    // A binding reading the very image this draw renders into would sample
    // pixels the pass is writing, or has discarded on entry when it clears
    // the target. One image named as two targets would take two outputs at
    // once. A target carrying no image is its own error, raised where the
    // attachment is recorded.
    let mut target_images = Vec::new();
    let mut resolve_attachment_target = |surface_id: &str, role: &str| {
        let registration = textures_resolved
            .resolve(host_gpu_context, surface_id)
            .map_err(|refusal| {
                Error::GpuError(format!(
                    "{role} {surface_id:?} is not something this graph can resolve to a \
                     device texture: {refusal}"
                ))
            })?;
        let clashing_binding =
            registration
                .texture()
                .vulkan_inner()
                .image()
                .and_then(|target_image| {
                    bound_inputs.iter().find(|input| {
                        input.surface_bound_resource.bound_image() == Some(target_image)
                    })
                });
        if let Some(clashing) = clashing_binding {
            return Err(Error::GpuError(format!(
                "binding `{}` (surface {:?}) and {role} {surface_id:?} name one texture; \
                 a pass cannot sample a texture it is drawing into",
                clashing.name, clashing.target_id
            )));
        }
        if let Some(target_image) = registration.texture().vulkan_inner().image() {
            if let Some((_, earlier_role)) = target_images
                .iter()
                .find(|(image, _)| *image == target_image)
            {
                return Err(Error::GpuError(format!(
                    "{role} {surface_id:?} is also this draw's {earlier_role}; each \
                     target takes its own output, so a draw names a texture as one target only"
                )));
            }
            target_images.push((target_image, role.to_string()));
        }
        Ok(registration)
    };
    let mut color_targets = Vec::with_capacity(resolved.color_targets.len());
    for (index, target) in resolved.color_targets.iter().enumerate() {
        let surface_id = surface_id_of(target.resource)?;
        let registration = resolve_attachment_target(surface_id, &format!("color target {index}"))?;
        color_targets.push((surface_id, registration, target));
    }
    let depth_target = resolved
        .depth_target
        .as_ref()
        .map(|target| {
            let surface_id = surface_id_of(target.resource)?;
            resolve_attachment_target(surface_id, "depth target")
                .map(|registration| (surface_id, registration, target))
        })
        .transpose()?;

    let mut accesses = Vec::new();
    for input in &bound_inputs {
        let declared = resolved
            .declared_specs
            .iter()
            .find(|spec| spec.binding == input.binding_slot);
        let stages = declared.map_or(PassStages::NONE, |spec| pass_stages_of(spec.stages));
        let (resource, usage, subresources) = match &input.surface_bound_resource {
            SurfaceBoundKernelBindingResource::SampledTexture(registration) => (
                bound.resource_of_the_surface(
                    input.target_id,
                    BoundResource::Texture(registration.clone()),
                ),
                AccessUsage::SampledRead {
                    binding: input.binding_slot,
                    element: input.element,
                },
                every_subresource_of(registration.texture()),
            ),
            SurfaceBoundKernelBindingResource::StorageImage(registration) => (
                bound.resource_of_the_surface(
                    input.target_id,
                    BoundResource::Texture(registration.clone()),
                ),
                AccessUsage::StorageImage {
                    binding: input.binding_slot,
                    access: StorageAccess::ReadWrite,
                },
                SubresourceRange {
                    mip_levels: 0..1,
                    array_layers: 0..registration.texture().shape().drawable_layer_count(),
                },
            ),
            SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => (
                bound.resource_of_the_surface(
                    input.target_id,
                    BoundResource::StorageBuffer(buffer.clone()),
                ),
                AccessUsage::StorageBuffer {
                    binding: input.binding_slot,
                    access: storage_access_of_a_graphics_binding(declared),
                },
                SubresourceRange::FIRST_LEVEL_OF_THE_FIRST_LAYER,
            ),
        };
        accesses.push(ResourceAccess::of(resource, usage, stages).of_subresources(subresources));
    }
    for vertex_buffer in &geometry.vertex_buffers {
        let resource = bound.resource_of_the_surface(
            surface_id_of(vertex_buffer.resource)?,
            BoundResource::GeometryBuffer(vertex_buffer.buffer.clone()),
        );
        accesses.push(ResourceAccess::of(
            resource,
            AccessUsage::VertexBuffer {
                binding: vertex_buffer.binding,
                byte_offset: vertex_buffer.offset,
            },
            PassStages::VERTEX_INPUT,
        ));
    }
    if let Some(index_buffer) = &geometry.index_buffer {
        let resource = bound.resource_of_the_surface(
            surface_id_of(index_buffer.resource)?,
            BoundResource::GeometryBuffer(index_buffer.buffer.clone()),
        );
        accesses.push(ResourceAccess::of(
            resource,
            AccessUsage::IndexBuffer {
                byte_offset: index_buffer.offset,
                index_type: index_buffer.index_type,
            },
            PassStages::VERTEX_INPUT,
        ));
    }
    for (index, (surface_id, registration, target)) in color_targets.iter().enumerate() {
        let resource =
            bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()));
        let location = u32::try_from(index).map_err(|_| {
            Error::GpuError("a draw names more color targets than a u32 counts".to_string())
        })?;
        accesses.push(
            ResourceAccess {
                store: Some(target.store),
                ..ResourceAccess::target(
                    resource,
                    AccessUsage::ColorTarget { location },
                    target.load,
                )
            }
            .of_subresources(SubresourceRange::level_of_layer(
                target.mip_level,
                target.array_layer,
            )),
        );
    }
    if let Some((surface_id, registration, target)) = &depth_target {
        let resource =
            bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()));
        let is_only_tested = !kernel.depth_stencil().writes_depth()
            && (target.load, target.store) == (LoadOp::Load, StoreOp::Store);
        let usage = if is_only_tested {
            AccessUsage::DepthTargetOnlyTested
        } else {
            AccessUsage::DepthTarget
        };
        accesses.push(
            ResourceAccess {
                store: Some(target.store),
                ..ResourceAccess::target(resource, usage, target.load)
            }
            .of_subresources(SubresourceRange::level_of_layer(
                target.mip_level,
                target.array_layer,
            )),
        );
    }

    let (viewport, scissor) = match values.and_then(|values| values.viewport_and_scissor) {
        Some((viewport, scissor)) => (Some(viewport), Some(scissor)),
        None => (resolved.viewport, resolved.scissor),
    };
    let raster_draw = match resolved.kind {
        EscalateRequestDrawPassDrawKind::Draw => RasterDraw::Draw(DrawCall {
            vertex_count: counts.vertex_count,
            instance_count: counts.instance_count,
            first_vertex: counts.first_vertex,
            first_instance: counts.first_instance,
            viewport,
            scissor,
        }),
        EscalateRequestDrawPassDrawKind::DrawIndexed => RasterDraw::DrawIndexed(DrawIndexedCall {
            index_count: counts.index_count,
            instance_count: counts.instance_count,
            first_index: counts.first_index,
            vertex_offset: counts.vertex_offset,
            first_instance: counts.first_instance,
            viewport,
            scissor,
        }),
    };
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Raster(RasterPass {
            kernel: DeclaredKernel {
                kernel_id: bound_kernel_id,
                interface: Arc::clone(&resolved.interface),
            },
            draw: raster_draw,
            extent: resolved.extent,
            push_constants,
            uniform_buffers,
        }),
        accesses,
    })
}

/// The load op `target`, the draw's `role`, starts from: its clear value,
/// read as one of the aspect of `cleared_to_where_it_names_none`, else that
/// value.
fn target_load_op(
    target: &EscalateRequestPassTarget,
    role: &str,
    cleared_to_where_it_names_none: ClearValue,
) -> Result<LoadOp> {
    match (target.load, &target.clear_value) {
        (EscalateRequestTargetLoadOp::Clear, None) => {
            Ok(LoadOp::Clear(cleared_to_where_it_names_none))
        }
        (EscalateRequestTargetLoadOp::Clear, Some(values)) => {
            let is_depth = matches!(cleared_to_where_it_names_none, ClearValue::Depth(_));
            clear_value_of_the_wire(values, is_depth)
                .map(LoadOp::Clear)
                .map_err(|wrong_count| Error::GpuError(format!("{role} {wrong_count}")))
        }
        (EscalateRequestTargetLoadOp::Load, None) => Ok(LoadOp::Load),
        (EscalateRequestTargetLoadOp::DontCare, None) => Ok(LoadOp::DontCare),
        (EscalateRequestTargetLoadOp::Load | EscalateRequestTargetLoadOp::DontCare, Some(_)) => {
            Err(Error::GpuError(format!(
                "{role} names a clear value and is not cleared; only a target whose load is \
                 `clear` takes one"
            )))
        }
    }
}

/// The store op `target` names.
fn target_store_op(target: &EscalateRequestPassTarget) -> StoreOp {
    match target.store {
        EscalateRequestTargetStoreOp::Store => StoreOp::Store,
        EscalateRequestTargetStoreOp::Discard => StoreOp::Discard,
    }
}
