// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::super::graphics::what_a_binding_of_the_kind_takes;
use super::super::handle_lifecycle::{
    ComputeKernelHold, EscalateHandleRegistry, KernelTheHelperRuns,
};
use super::super::hex_encoded_wire_bytes::decode_hex;
use super::super::kernel_sampler_choice::kernel_sampler_choices_from_wire;
use super::super::kernel_shader_stage_source::registered_shader_stage_source;
use super::super::pass_lists::{
    DispatchValuesForOneTick, PerFrameSlotsOfOneDispatch, PerFrameValueKind, PerFrameValueOfAPass,
    WhatASelectorsPlaceTakes, refuse_a_push_constants_slot_on_a_kernel_declaring_none,
};
use super::super::surface_bound_kernel_binding::{
    BoundSurfaceUnderKindClashCheck, KernelBindingPlannedOverTheListsResources,
    PlannedSurfaceBoundKernelBinding, TexturesResolvedOnce, reflected_kernel_binding_response,
    refuse_one_image_bound_as_two_kinds, resolve_surface_bound_kernel_binding_resource,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestDispatchPass, EscalateRequestDispatchPassSlots,
    EscalateRequestRegisterComputeKernel, EscalateRequestSelectorChooses,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::pass_declaration::PassDeclaration;
use crate::core::context::{
    BoundKernel, BoundResource, GpuContextLimitedAccess, PassListBoundForOneSubmission,
    SurfaceBoundKernelBindingResource,
};
use crate::core::rhi::{
    ComputeBindingSpec, ShaderCompilationTargetStage, SurfaceBoundKernelBindingKind,
};

/// The binding kind a wire enum names.
pub(super) fn compute_binding_kind_from_wire(
    kind: EscalateComputeBindingKind,
) -> crate::core::rhi::ComputeBindingKind {
    use crate::core::rhi::ComputeBindingKind;
    match kind {
        EscalateComputeBindingKind::AccelerationStructure => {
            ComputeBindingKind::AccelerationStructure
        }
        EscalateComputeBindingKind::SampledImage => ComputeBindingKind::SampledImage,
        EscalateComputeBindingKind::SampledTexture => ComputeBindingKind::SampledTexture,
        EscalateComputeBindingKind::StorageBuffer => ComputeBindingKind::StorageBuffer,
        EscalateComputeBindingKind::StorageImage => ComputeBindingKind::StorageImage,
        EscalateComputeBindingKind::UniformBuffer => ComputeBindingKind::UniformBuffer,
    }
}

/// The wire enum for a binding kind.
pub(super) fn compute_binding_kind_to_wire(
    kind: crate::core::rhi::ComputeBindingKind,
) -> EscalateComputeBindingKind {
    use crate::core::rhi::ComputeBindingKind;
    match kind {
        ComputeBindingKind::AccelerationStructure => {
            EscalateComputeBindingKind::AccelerationStructure
        }
        ComputeBindingKind::SampledImage => EscalateComputeBindingKind::SampledImage,
        ComputeBindingKind::SampledTexture => EscalateComputeBindingKind::SampledTexture,
        ComputeBindingKind::StorageBuffer => EscalateComputeBindingKind::StorageBuffer,
        ComputeBindingKind::StorageImage => EscalateComputeBindingKind::StorageImage,
        ComputeBindingKind::UniformBuffer => EscalateComputeBindingKind::UniformBuffer,
    }
}

/// Build a compute kernel for a subprocess customer, against `GpuContext`.
///
/// Reflection derives the binding shape and its names; the request's own
/// declaration is checked against it rather than replacing it. Re-registering
/// an identical kernel is a cache hit and answers with the same `kernel_id`.
/// Each registration is the helper's to release with `release_handle`, and its
/// teardown releases the ones it never did.
///
/// The shader arrives as Slang `source` the engine compiles, or as the
/// pre-compiled `spv_hex` escape hatch.
///
/// Failure modes (each an [`EscalateResponse::Err`] keyed by the request_id):
/// 1. Neither `source` nor `spv_hex` supplied, or both.
/// 2. `stage` names something other than `compute`, or nothing that is a
///    stage at all.
/// 3. `source` does not compile, or declares a non-`main` entry point.
/// 4. `spv_hex` doesn't decode as hex bytes.
/// 5. The blob's `OpName` decorations were stripped — bindings resolve by
///    name, so an unnamed binding cannot be bound at all.
/// 6. The declaration disagrees with reflection on a name or a kind.
/// 7. Push-constant size mismatch, or pipeline build failure.
pub(in super::super) fn handle_register_compute_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    req: EscalateRequestRegisterComputeKernel,
) -> EscalateResponse {
    // Parsed before it is judged, so a misspelling and a real-but-wrong stage
    // get different answers: one lists the stages that exist, the other says
    // which one this op means.
    if !req.stage.is_empty() {
        match ShaderCompilationTargetStage::from_wire_name(&req.stage) {
            Ok(ShaderCompilationTargetStage::Compute) => {}
            Ok(other) => {
                return EscalateResponse::Err(EscalateResponseErr {
                    request_id: rid,
                    message: format!(
                        "register_compute_kernel carries stage `{}`; this op registers a \
                         compute kernel, so the only stage it compiles for is `{}`",
                        other.wire_name(),
                        ShaderCompilationTargetStage::Compute.wire_name()
                    ),
                });
            }
            Err(e) => {
                return EscalateResponse::Err(EscalateResponseErr {
                    request_id: rid,
                    message: format!("register_compute_kernel: {e}"),
                });
            }
        }
    }

    let shader_source = match registered_shader_stage_source(
        "",
        &req.source,
        &req.spv_hex,
        ShaderCompilationTargetStage::Compute,
        &req.entry_point,
    ) {
        Ok(shader_source) => shader_source,
        Err(e) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message: format!("register_compute_kernel: {e}"),
            });
        }
    };

    let spv = match shader_source.spirv(sandbox) {
        Ok(spv) => spv,
        Err(e) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message: format!("register_compute_kernel: {e}"),
            });
        }
    };

    let declared: Vec<crate::core::rhi::ComputeBindingDeclaration> = req
        .bindings
        .iter()
        .map(|wire| crate::core::rhi::ComputeBindingDeclaration {
            name: wire.name.clone(),
            kind: compute_binding_kind_from_wire(wire.kind),
        })
        .collect();
    let sampler_choices = match kernel_sampler_choices_from_wire(&req.samplers) {
        Ok(sampler_choices) => sampler_choices,
        Err(e) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message: format!("register_compute_kernel: {e}"),
            });
        }
    };

    let registered = sandbox.build_a_kernel_outside_the_escalate_gate(|full| {
        let (kernel_id, kernel) = full.create_or_reuse_compute_kernel(
            &spv,
            req.push_constant_size,
            &declared,
            shader_source.entry_point(),
            &sampler_choices,
        )?;
        // The caller dispatches by name and only the shader knows which kind
        // each name is, so the shape goes back with the id.
        let bindings = kernel
            .bindings()
            .iter()
            .map(|spec| {
                reflected_kernel_binding_response(
                    &kernel_id,
                    spec.binding,
                    compute_binding_kind_to_wire(spec.kind).wire_name(),
                    spec.name.as_deref(),
                )
            })
            .collect::<crate::core::error::Result<Vec<_>>>();
        // The helper dispatches through descriptor sets of its own, so its
        // dispatches and another helper's of the same kernel never take each
        // other's sets.
        let held = bindings.and_then(|bindings| {
            registry.hold_a_compute_kernel_registration_over_the_helpers_own_kernel(
                &kernel_id, &kernel,
            )?;
            Ok(bindings)
        });
        match held {
            Ok(bindings) => Ok((kernel_id, bindings)),
            Err(e) => {
                full.release_compute_kernel(&kernel_id);
                Err(e)
            }
        }
    });

    match registered {
        Ok((kernel_id, bindings)) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id: kernel_id,
            bindings: Some(bindings),
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("register_compute_kernel failed: {e}"),
        }),
    }
}

/// One binding a dispatch supplies: the shader's name for it, the kind the
/// caller believes is there, and what it targets: the surface id a run
/// resolves, or the place in a pass list's resources each tick of the list
/// resolves a surface for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SuppliedComputeBinding<Name, Target> {
    pub(super) name: Name,
    pub(super) kind: EscalateComputeBindingKind,
    pub(super) target: Target,
}

/// Match a dispatch's supplied bindings against the kernel's declared ones.
///
/// Every failure here is raised before any resource is bound and long before a
/// submission, and every message names the shader's own bindings. Bindings do
/// not persist on a kernel, so a dispatch supplies all of them or none:
///
/// - **duplicate** — one name supplied twice. Not expressible in a Python
///   mapping, which is why this is checked against the wire array rather than
///   left to the caller's language.
/// - **unknown** — a name the shader does not declare.
/// - **missing** — a declared name the dispatch omitted. There is no implicit
///   default and no carried-over value.
/// - **kind mismatch** — a name supplied as a kind the shader disagrees with.
/// - **unbindable kind** — a declared kind no surface can be named for
///   (uniform buffers, samplerless images). Checked here so the plan is total
///   before any `set_*` call mutates the kernel's staged bindings.
pub(super) fn plan_supplied_compute_bindings<Name: AsRef<str>, Target>(
    supplied: Vec<SuppliedComputeBinding<Name, Target>>,
    declared: &[crate::core::rhi::ComputeBindingSpec],
) -> crate::core::error::Result<Vec<PlannedSurfaceBoundKernelBinding<Name, Target>>> {
    use crate::core::error::Error;
    use crate::core::rhi::ComputeBindingKind;

    let declared_names: Vec<&str> = declared.iter().filter_map(|s| s.name.as_deref()).collect();
    // Built only when a refusal fires — this runs per frame, and the happy
    // path should not pay for the error text.
    let shader_declares = || crate::core::rhi::quote_declared_shader_binding_names(&declared_names);

    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for wire in &supplied {
        if !seen.insert(wire.name.as_ref()) {
            return Err(Error::GpuError(format!(
                "binding `{}` was supplied twice; this shader declares {}, each supplied \
                 exactly once per dispatch",
                wire.name.as_ref(),
                shader_declares()
            )));
        }
    }

    for name in &declared_names {
        if !seen.contains(name) {
            return Err(Error::GpuError(format!(
                "binding `{name}` was not supplied; bindings do not persist between dispatches, \
                 so every dispatch supplies all of {}",
                shader_declares()
            )));
        }
    }

    let mut planned = Vec::with_capacity(supplied.len());
    for wire in supplied {
        let name = wire.name.as_ref();
        let spec = declared
            .iter()
            .find(|spec| spec.name.as_deref() == Some(name))
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "binding `{name}` is not one this shader declares; it declares {}",
                    shader_declares()
                ))
            })?;
        let supplied_kind = compute_binding_kind_from_wire(wire.kind);
        if spec.kind != supplied_kind {
            return Err(Error::GpuError(format!(
                "binding `{name}` was supplied as {:?} but this shader declares it {:?}",
                supplied_kind, spec.kind
            )));
        }
        let surface_bound_kind = match spec.kind {
            ComputeBindingKind::StorageImage => SurfaceBoundKernelBindingKind::StorageImage,
            ComputeBindingKind::SampledTexture => SurfaceBoundKernelBindingKind::SampledTexture,
            ComputeBindingKind::StorageBuffer => SurfaceBoundKernelBindingKind::StorageBuffer,
            ComputeBindingKind::AccelerationStructure => {
                SurfaceBoundKernelBindingKind::AccelerationStructure
            }
            ComputeBindingKind::SampledImage | ComputeBindingKind::UniformBuffer => {
                return Err(Error::GpuError(format!(
                    "binding `{name}` is {}, which a dispatch cannot bind by surface id",
                    compute_binding_kind_to_wire(spec.kind).wire_name()
                )));
            }
        };
        planned.push(PlannedSurfaceBoundKernelBinding {
            binding_slot: spec.binding,
            element: 0,
            kind: surface_bound_kind,
            name: wire.name,
            target: wire.target,
        });
    }
    Ok(planned)
}

/// One dispatch of a list resolved once: its kernel, the plan of its
/// bindings over the list's resources, its group counts and its push
/// constants decoded.
pub(in super::super) struct DispatchResolvedOnce {
    kernel_id: String,
    kernel: KernelTheHelperRuns<crate::vulkan::rhi::VulkanComputeKernel>,
    interface: Arc<crate::core::context::pass_declaration::KernelInterface>,
    bindings: Vec<KernelBindingPlannedOverTheListsResources>,
    group_count: [u32; 3],
    push_constants: Vec<u8>,
}

impl DispatchResolvedOnce {
    /// Dispatch through the helper's own kernel from now on where the helper
    /// has registered the dispatch's kernel since the dispatch was resolved,
    /// answering the hold of that registration; `None` where nothing changed.
    /// Both are of one kernel id, so of one shader and its bindings, and
    /// nothing else resolved for the dispatch changes.
    pub(in super::super) fn dispatch_through_the_helpers_own_kernel_once_registered(
        &mut self,
        registry: &EscalateHandleRegistry,
    ) -> Option<ComputeKernelHold> {
        let mut hold = None;
        let kernel_id = &self.kernel_id;
        self.kernel
            .run_the_helpers_own(|| {
                hold = Some(registry.compute_kernel_hold_of(kernel_id)?);
                registry.the_helpers_own_compute_kernel(kernel_id)
            })
            .then_some(hold)?
    }

    /// The values of this dispatch `slots` takes per frame; refused for push
    /// constants where the kernel declares none.
    pub(in super::super) fn per_frame_slots_of(
        &self,
        slots: EscalateRequestDispatchPassSlots,
    ) -> crate::core::error::Result<PerFrameSlotsOfOneDispatch> {
        let EscalateRequestDispatchPassSlots {
            push_constants,
            group_count,
        } = slots;
        refuse_a_push_constants_slot_on_a_kernel_declaring_none(
            push_constants,
            self.kernel.push_constant_size(),
            &self.kernel_id,
        )?;
        Ok(PerFrameSlotsOfOneDispatch {
            push_constants,
            group_count,
        })
    }

    /// The id of the compute kernel this dispatch runs.
    pub(in super::super) fn kernel_id(&self) -> &str {
        &self.kernel_id
    }

    /// Each binding of this dispatch, planned over the list's resources.
    pub(in super::super) fn bindings_planned(
        &self,
    ) -> &[KernelBindingPlannedOverTheListsResources] {
        &self.bindings
    }

    /// Each value `slots` takes per frame, in the order a delta's arena lays
    /// them out, with its bytes: the push constants the kernel declares, and
    /// the group counts.
    pub(in super::super) fn per_frame_values_of(
        &self,
        slots: &PerFrameSlotsOfOneDispatch,
    ) -> Vec<PerFrameValueOfAPass> {
        PerFrameValueKind::push_constants(slots.push_constants, self.kernel.push_constant_size())
            .into_iter()
            .chain(PerFrameValueKind::GroupCount.fixed(slots.group_count))
            .collect()
    }

    /// What the binding `chooses` names takes; `None` where the dispatch
    /// binds none such, and for a target, which a dispatch has none of.
    pub(in super::super) fn what_a_selector_s_place_takes(
        &self,
        chooses: &EscalateRequestSelectorChooses,
    ) -> Option<WhatASelectorsPlaceTakes> {
        chooses.place_it_chooses_among(
            self.bindings.iter().map(|plan| {
                (
                    plan.name.as_str(),
                    plan.element,
                    what_a_binding_of_the_kind_takes(plan.kind),
                )
            }),
            std::iter::empty(),
            None,
        )
    }

    /// The place in the list's resources the binding `chooses` names reads,
    /// as [`EscalateRequestSelectorChooses::place_it_chooses_among`] finds
    /// it; `None` where the dispatch binds none such, and for a target, which
    /// a dispatch has none of.
    pub(in super::super) fn place_a_selector_chooses(
        &mut self,
        chooses: &EscalateRequestSelectorChooses,
    ) -> Option<&mut u32> {
        chooses.place_it_chooses_among(
            self.bindings
                .iter_mut()
                .map(|plan| (plan.name.as_str(), plan.element, &mut plan.target)),
            std::iter::empty(),
            None,
        )
    }
}

/// Resolve one dispatch of a list once: its kernel looked up, and every
/// binding it names planned against the shader's own over the list's
/// resources, each named by its place in the list, which the list checked;
/// its push constants decoded.
pub(in super::super) fn resolve_one_dispatch(
    host_gpu_context: &crate::core::context::GpuContext,
    registry: &EscalateHandleRegistry,
    request: EscalateRequestDispatchPass,
) -> crate::core::error::Result<DispatchResolvedOnce> {
    use crate::core::context::pass_declaration::KernelInterface;
    use crate::core::error::Error;

    let EscalateRequestDispatchPass {
        name: _,
        kernel_id,
        bindings,
        group_count_x,
        group_count_y,
        group_count_z,
        push_constants_hex,
        enable_bit: _,
        slots: _,
    } = request;
    let push_constants = decode_hex(&push_constants_hex)
        .map_err(|refusal| Error::GpuError(format!("push_constants_hex decode: {refusal}")))?;
    let kernel = registry
        .compute_kernel_the_helper_dispatches(host_gpu_context, &kernel_id)
        .ok_or_else(|| Error::GpuError(format!("no kernel registered under id {kernel_id:?}")))?;
    let supplied = bindings
        .into_iter()
        .map(|wire| SuppliedComputeBinding {
            name: wire.name,
            kind: wire.kind,
            target: wire.resource,
        })
        .collect();
    let declared = kernel.host_inner().bindings();
    let bindings = plan_supplied_compute_bindings(supplied, declared)?;
    let interface = Arc::new(KernelInterface::of_compute_kernel_bindings(declared));
    Ok(DispatchResolvedOnce {
        kernel_id,
        kernel,
        interface,
        bindings,
        group_count: [group_count_x, group_count_y, group_count_z],
        push_constants,
    })
}

/// Declare `resolved` for one tick as the compute pass `name` of `bound`'s
/// list, with `values` in place of those it was resolved with: every
/// binding resolved to the surface `surface_id_of` names for its resource
/// this tick, each bound in the list's table, refused as `surface_id_of`
/// refuses a resource. Textures resolve through
/// `textures_resolved`, shared by the whole list, so a surface two passes
/// name is one image the recording tracks.
pub(in super::super) fn declare_one_dispatch_for_a_tick<'list>(
    host_gpu_context: &crate::core::context::GpuContext,
    resolved: &DispatchResolvedOnce,
    values: Option<&DispatchValuesForOneTick<'_>>,
    surface_id_of: &dyn Fn(u32) -> crate::core::error::Result<&'list str>,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> crate::core::error::Result<PassDeclaration> {
    use crate::core::context::pass_declaration::{
        AccessUsage, ComputePass, DeclaredKernel, PassKind, PassStages, ResourceAccess,
        StorageAccess, SubresourceRange,
    };

    let kernel = &resolved.kernel;
    let bound_kernel_id = bound.bind_the_kernel(
        &resolved.kernel_id,
        BoundKernel::Compute(Arc::clone(kernel)),
    );
    let planned: Vec<_> = resolved
        .bindings
        .iter()
        .map(|plan| surface_id_of(plan.target).map(|target_id| (plan, target_id)))
        .collect::<crate::core::error::Result<_>>()?;
    let mut resolved_resources = Vec::with_capacity(planned.len());
    for (plan, target_id) in &planned {
        resolved_resources.push(resolve_surface_bound_kernel_binding_resource(
            host_gpu_context,
            plan.kind,
            &plan.name,
            target_id,
            textures_resolved,
        )?);
    }
    refuse_one_image_bound_as_two_kinds(
        "a dispatch",
        &resolved_resources
            .iter()
            .zip(&planned)
            .map(
                |(surface_bound_resource, (plan, target_id))| BoundSurfaceUnderKindClashCheck {
                    name: &plan.name,
                    target_id,
                    surface_bound_resource,
                },
            )
            .collect::<Vec<_>>(),
    )?;

    let mut accesses = Vec::with_capacity(planned.len());
    for ((plan, target_id), surface_bound_resource) in planned.iter().zip(resolved_resources) {
        let (resource, usage, subresources) = match surface_bound_resource {
            SurfaceBoundKernelBindingResource::SampledTexture(registration) => {
                let every_level_of_every_layer = SubresourceRange {
                    mip_levels: 0..registration.texture().mip_level_count(),
                    array_layers: 0..registration.texture().shape().array_layer_count(),
                };
                (
                    bound.resource_of_the_surface(target_id, BoundResource::Texture(registration)),
                    AccessUsage::SampledRead {
                        binding: plan.binding_slot,
                        element: 0,
                    },
                    every_level_of_every_layer,
                )
            }
            SurfaceBoundKernelBindingResource::StorageImage(registration) => {
                let level_0_of_every_layer = SubresourceRange {
                    mip_levels: 0..1,
                    array_layers: 0..registration.texture().shape().array_layer_count(),
                };
                (
                    bound.resource_of_the_surface(target_id, BoundResource::Texture(registration)),
                    AccessUsage::StorageImage {
                        binding: plan.binding_slot,
                        access: StorageAccess::ReadWrite,
                    },
                    level_0_of_every_layer,
                )
            }
            SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => {
                // A tensor is taken as written whatever the shader declares:
                // its completion value is named to other processes.
                let written = !buffer.is_bound_as_geometry()
                    || kernel
                        .host_inner()
                        .bindings()
                        .iter()
                        .find(|declared| declared.binding == plan.binding_slot)
                        .is_none_or(ComputeBindingSpec::written_by_the_shader);
                (
                    bound.resource_of_the_surface(
                        target_id,
                        BoundResource::of_a_buffer_a_shader_binds(buffer),
                    ),
                    AccessUsage::StorageBuffer {
                        binding: plan.binding_slot,
                        access: StorageAccess::read_unless_written(written),
                    },
                    SubresourceRange::FIRST_LEVEL_OF_THE_FIRST_LAYER,
                )
            }
            SurfaceBoundKernelBindingResource::AccelerationStructure(top_level) => {
                accesses.push(
                    bound.trace_through_the_acceleration_structure(plan.binding_slot, top_level),
                );
                continue;
            }
        };
        accesses.push(
            ResourceAccess::of(resource, usage, PassStages::COMPUTE_SHADER)
                .of_subresources(subresources),
        );
    }
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Compute(ComputePass {
            kernel: DeclaredKernel {
                kernel_id: bound_kernel_id,
                interface: Arc::clone(&resolved.interface),
            },
            group_count: values
                .and_then(|values| values.group_count)
                .unwrap_or(resolved.group_count),
            push_constants: values
                .and_then(|values| values.push_constants)
                .map_or_else(|| resolved.push_constants.clone(), <[u8]>::to_vec),
            uniform_buffers: Vec::new(),
        }),
        accesses,
    })
}
