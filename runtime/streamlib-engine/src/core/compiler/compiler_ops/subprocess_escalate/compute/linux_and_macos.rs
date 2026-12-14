// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::super::hex_encoded_wire_bytes::decode_hex;
use super::super::kernel_sampler_choice::kernel_sampler_choices_from_wire;
use super::super::kernel_shader_stage_source::registered_shader_stage_source;
use super::super::surface_bound_kernel_binding::{
    BoundSurfaceUnderKindClashCheck, TexturesResolvedOnce, reflected_kernel_binding_response,
    refuse_one_image_bound_as_two_kinds, resolve_surface_bound_kernel_binding_resource,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestDispatchPass, EscalateRequestRegisterComputeKernel,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::pass_declaration::PassDeclaration;
use crate::core::context::{
    BoundKernel, BoundResource, GpuContextLimitedAccess, PassListBoundForOneSubmission,
    SurfaceBoundKernelBindingResource,
};
use crate::core::rhi::{ShaderCompilationTargetStage, SurfaceBoundKernelBindingKind};

/// The binding kind a wire enum names.
pub(super) fn compute_binding_kind_from_wire(
    kind: EscalateComputeBindingKind,
) -> crate::core::rhi::ComputeBindingKind {
    use crate::core::rhi::ComputeBindingKind;
    match kind {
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

    // Answered from inside the escalate, so a trailing device-idle wait that
    // fails after the kernel was registered still hands the helper the id its
    // registration is released by.
    let mut registered = None;
    let escalated = sandbox.escalate(|full| {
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
        let bindings = match bindings {
            Ok(bindings) => bindings,
            Err(e) => {
                full.release_compute_kernel(&kernel_id);
                return Err(e);
            }
        };
        registry.hold_compute_kernel_registration_for_the_helper(&kernel_id);
        registered = Some((kernel_id, bindings));
        Ok(())
    });

    match (registered, escalated) {
        (Some((kernel_id, bindings)), escalated) => {
            if let Err(e) = escalated {
                tracing::warn!(
                    kernel_id,
                    "register_compute_kernel: the kernel is registered, but the device-idle wait after it failed: {e}"
                );
            }
            EscalateResponse::Ok(EscalateResponseOk {
                request_id: rid,
                handle_id: kernel_id,
                bindings: Some(bindings),
                ..Default::default()
            })
        }
        (None, Err(e)) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("register_compute_kernel failed: {e}"),
        }),
        (None, Ok(())) => unreachable!("an escalate that registered no kernel answers its error"),
    }
}

/// One binding a dispatch supplies: the shader's name for it, the kind the
/// caller believes is there, and the surface it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SuppliedComputeBinding<'a> {
    pub(super) name: &'a str,
    pub(super) kind: EscalateComputeBindingKind,
    pub(super) target_id: &'a str,
}

/// What one validated binding resolved to: the slot to write, the kind to
/// write it as, and the surface to look up.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PlannedComputeBinding<'a> {
    pub(super) binding: u32,
    pub(super) kind: SurfaceBoundKernelBindingKind,
    pub(super) name: &'a str,
    pub(super) target_id: &'a str,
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
pub(super) fn plan_supplied_compute_bindings<'a>(
    supplied: &[SuppliedComputeBinding<'a>],
    declared: &'a [crate::core::rhi::ComputeBindingSpec],
) -> crate::core::error::Result<Vec<PlannedComputeBinding<'a>>> {
    use crate::core::error::Error;
    use crate::core::rhi::ComputeBindingKind;

    let declared_names: Vec<&str> = declared.iter().filter_map(|s| s.name.as_deref()).collect();
    // Built only when a refusal fires — this runs per frame, and the happy
    // path should not pay for the error text.
    let shader_declares = || crate::core::rhi::quote_declared_shader_binding_names(&declared_names);

    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for wire in supplied {
        if !seen.insert(wire.name) {
            return Err(Error::GpuError(format!(
                "binding `{}` was supplied twice; this shader declares {}, each supplied \
                 exactly once per dispatch",
                wire.name,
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
        let spec = declared
            .iter()
            .find(|s| s.name.as_deref() == Some(wire.name))
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "binding `{}` is not one this shader declares; it declares {}",
                    wire.name,
                    shader_declares()
                ))
            })?;
        let supplied_kind = compute_binding_kind_from_wire(wire.kind);
        if spec.kind != supplied_kind {
            return Err(Error::GpuError(format!(
                "binding `{}` was supplied as {:?} but this shader declares it {:?}",
                wire.name, supplied_kind, spec.kind
            )));
        }
        let surface_bound_kind = match spec.kind {
            ComputeBindingKind::StorageImage => SurfaceBoundKernelBindingKind::StorageImage,
            ComputeBindingKind::SampledTexture => SurfaceBoundKernelBindingKind::SampledTexture,
            ComputeBindingKind::StorageBuffer => SurfaceBoundKernelBindingKind::StorageBuffer,
            ComputeBindingKind::SampledImage | ComputeBindingKind::UniformBuffer => {
                return Err(Error::GpuError(format!(
                    "binding `{}` is {}, which a dispatch cannot bind by surface id",
                    wire.name,
                    compute_binding_kind_to_wire(spec.kind).wire_name()
                )));
            }
        };
        planned.push(PlannedComputeBinding {
            binding: spec.binding,
            kind: surface_bound_kind,
            name: wire.name,
            target_id: wire.target_id,
        });
    }
    Ok(planned)
}

/// Resolve one dispatch of a pass list, its kernel and every binding it names
/// planned against the shader's own, into the compute pass `name` of `bound`'s
/// list, each surface it names bound in the list's table. Textures resolve
/// through `textures_resolved`, shared by the whole list, so a surface two
/// passes name is one image the recording tracks.
pub(in super::super) fn declare_one_dispatch<'list>(
    host_gpu_context: &crate::core::context::GpuContext,
    req: &EscalateRequestDispatchPass,
    surface_id_of: &dyn Fn(u32) -> crate::core::error::Result<&'list str>,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> crate::core::error::Result<PassDeclaration> {
    use crate::core::context::pass_declaration::{
        AccessUsage, ComputePass, DeclaredKernel, KernelInterface, PassKind, PassStages,
        ResourceAccess, StorageAccess, SubresourceRange,
    };
    use crate::core::error::Error;

    let push_constants = decode_hex(&req.push_constants_hex)
        .map_err(|e| Error::GpuError(format!("push_constants_hex decode: {e}")))?;
    let kernel = host_gpu_context
        .compute_kernel_by_id(&req.kernel_id)
        .ok_or_else(|| {
            Error::GpuError(format!("no kernel registered under id {:?}", req.kernel_id))
        })?;
    bound.bind_the_kernel(&req.kernel_id, || BoundKernel::Compute(Arc::clone(&kernel)));
    let supplied = req
        .bindings
        .iter()
        .map(|wire| {
            Ok(SuppliedComputeBinding {
                name: wire.name.as_str(),
                kind: wire.kind,
                target_id: surface_id_of(wire.resource)?,
            })
        })
        .collect::<crate::core::error::Result<Vec<_>>>()?;
    // Borrowed, not cloned: this runs per frame, and the specs live on the
    // kernel for its whole life.
    let declared = kernel.host_inner().bindings();
    let planned = plan_supplied_compute_bindings(&supplied, declared)?;
    let mut resolved = Vec::with_capacity(planned.len());
    for binding in &planned {
        resolved.push(resolve_surface_bound_kernel_binding_resource(
            host_gpu_context,
            binding.kind,
            binding.name,
            binding.target_id,
            textures_resolved,
        )?);
    }
    refuse_one_image_bound_as_two_kinds(
        "a dispatch",
        &resolved
            .iter()
            .zip(&planned)
            .map(
                |(surface_bound_resource, plan)| BoundSurfaceUnderKindClashCheck {
                    name: plan.name,
                    target_id: plan.target_id,
                    surface_bound_resource,
                },
            )
            .collect::<Vec<_>>(),
    )?;

    let mut accesses = Vec::with_capacity(planned.len());
    for (plan, surface_bound_resource) in planned.iter().zip(resolved) {
        let (resource, usage, subresources) = match surface_bound_resource {
            SurfaceBoundKernelBindingResource::SampledTexture(registration) => {
                let every_level_of_every_layer = SubresourceRange {
                    mip_levels: 0..registration.texture().mip_level_count(),
                    array_layers: 0..registration.texture().shape().array_layer_count(),
                };
                (
                    bound.resource_of_the_surface(
                        plan.target_id,
                        BoundResource::Texture(registration),
                    ),
                    AccessUsage::SampledRead {
                        binding: plan.binding,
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
                    bound.resource_of_the_surface(
                        plan.target_id,
                        BoundResource::Texture(registration),
                    ),
                    AccessUsage::StorageImage {
                        binding: plan.binding,
                        access: StorageAccess::ReadWrite,
                    },
                    level_0_of_every_layer,
                )
            }
            SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => (
                bound.resource_of_the_surface(plan.target_id, BoundResource::StorageBuffer(buffer)),
                AccessUsage::StorageBuffer {
                    binding: plan.binding,
                    access: StorageAccess::ReadWrite,
                },
                SubresourceRange::FIRST_LEVEL_OF_THE_FIRST_LAYER,
            ),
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
                kernel_id: req.kernel_id.clone(),
                interface: Arc::new(KernelInterface::of_compute_kernel_bindings(declared)),
            },
            group_count: [req.group_count_x, req.group_count_y, req.group_count_z],
            push_constants,
            uniform_buffers: Vec::new(),
        }),
        accesses,
    })
}
