// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Public descriptor types for the compute-kernel RHI abstraction.
//!
//! Pattern follows production engines (Granite, Unreal RDG, bgfx): the kernel
//! author declares the binding shape once as data; the RHI reflects the SPIR-V
//! at kernel creation, validates the declaration matches, and from that point
//! on the user binds resources by slot via simple typed setters.

use std::borrow::Cow;

use rspirv_reflect::DescriptorType as RDescriptorType;

use crate::core::{Error, Result};

use super::{
    SamplerDescriptor, ShaderSpecializationConstant,
    refuse_an_array_sized_by_a_specialization_constant,
};

use super::kernel_binding_names::{
    quote_declared_shader_binding_names, reflect_spirv_without_what_rspirv_refuses,
    refuse_a_descriptor_set_other_than_set_0,
};

/// Kind of resource bound at a particular slot in a compute kernel's
/// descriptor set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputeBindingKind {
    /// Storage buffer (SSBO) — read/write, arbitrary byte access.
    StorageBuffer,
    /// Uniform buffer (UBO) — read-only, fixed-size, fast-path.
    UniformBuffer,
    /// Sampled image with a combined sampler — read-only with filtering /
    /// addressing baked into the descriptor: a Slang `Sampler2D`.
    SampledTexture,
    /// Sampled image without a combined sampler — read-only, addressed by
    /// integer coordinates through a Slang `Texture2D`'s `Load` (no
    /// filtering). Backs Vulkan `VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE`.
    SampledImage,
    /// Storage image — read/write, no filtering, exact pixel access.
    StorageImage,
    /// Top-level acceleration structure, which the shader traces rays through
    /// inline: a Slang `RaytracingAccelerationStructure` read by a `RayQuery`.
    AccelerationStructure,
}

/// The subset of any kernel's binding kinds that a dispatch, draw or trace
/// can name a surface, or an acceleration structure, for.
///
/// Narrower than its parent on purpose: a caller holding this has already
/// refused the uniform-buffer and samplerless kinds, so every match on it is
/// total with no panic arm to keep in sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceBoundKernelBindingKind {
    /// Written through `imageStore`; the descriptor requires `GENERAL`.
    StorageImage,
    /// Read through a combined sampler; the descriptor requires
    /// `SHADER_READ_ONLY_OPTIMAL`.
    SampledTexture,
    /// A tensor storage buffer, read and written as an SSBO; it has no layout.
    StorageBuffer,
    /// A top-level acceleration structure a dispatch traces rays through,
    /// named by the id its build answered; it has no layout, and nothing
    /// writes it once it is built.
    AccelerationStructure,
}

/// One binding declaration: (binding index, resource kind, the shader's own
/// name for the binding).
///
/// Set index is implicitly 0 — multi-set kernels are not supported today.
///
/// `name` is `None` on a declaration that asserts only slot and kind, and
/// `Some` on every spec the RHI has reconciled against the shader: the
/// numeric binding is what the descriptor set is built from, the name is
/// what a by-name dispatch resolves against.
///
/// `sampler` is how a [`ComputeBindingKind::SampledTexture`] binding samples,
/// [`SamplerDescriptor::LINEAR_CLAMP`] when `None`; a kernel refuses one on
/// any other kind.
///
/// `written_by_the_shader` is whether the shader may write the binding's
/// resource: `true` until a kernel is built, and `false` on a built kernel's
/// binding the shader declares it only reads, as Slang does a
/// `StructuredBuffer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputeBindingSpec {
    pub binding: u32,
    pub kind: ComputeBindingKind,
    pub name: Option<Cow<'static, str>>,
    pub sampler: Option<SamplerDescriptor>,
    pub(crate) written_by_the_shader: bool,
}

/// What a caller asserts about one binding before reflection has assigned it
/// a slot: the shader's name for it and the kind expected there.
///
/// Deliberately not a [`ComputeBindingSpec`]: a declaration has no slot, and
/// carrying a placeholder slot in a spec would put a meaningless number in a
/// field every resolved path treats as load-bearing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputeBindingDeclaration {
    pub name: String,
    pub kind: ComputeBindingKind,
}

/// Check a caller's binding declarations against what the shader's reflection
/// actually found, by name.
///
/// An empty declaration asserts nothing and the reflected shape stands alone.
/// Otherwise every declared name must exist in the shader with the kind the
/// caller claimed, and every reflected name must be accounted for — leaving a
/// shader binding unmentioned is how a dispatch silently binds nothing.
pub(crate) fn reconcile_compute_binding_declarations(
    declared: &[ComputeBindingDeclaration],
    reflected: &[ComputeBindingSpec],
) -> Result<()> {
    if declared.is_empty() {
        return Ok(());
    }
    let shader_names: Vec<&str> = reflected.iter().filter_map(|s| s.name.as_deref()).collect();
    for declaration in declared {
        let found = reflected
            .iter()
            .find(|r| r.name.as_deref() == Some(declaration.name.as_str()))
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "compute kernel declares a binding named `{}`, which this shader does \
                     not declare; the shader declares {}",
                    declaration.name,
                    quote_declared_shader_binding_names(&shader_names)
                ))
            })?;
        if found.kind != declaration.kind {
            return Err(Error::GpuError(format!(
                "compute binding `{}` was declared {:?} but this shader declares it {:?}",
                declaration.name, declaration.kind, found.kind
            )));
        }
    }
    for reflected_spec in reflected {
        let Some(name) = reflected_spec.name.as_deref() else {
            continue;
        };
        if !declared.iter().any(|d| d.name == name) {
            return Err(Error::GpuError(format!(
                "compute kernel leaves the shader's binding `{name}` undeclared; every binding \
                 the shader declares must be accounted for"
            )));
        }
    }
    Ok(())
}

impl ComputeBindingSpec {
    pub const fn storage_buffer(binding: u32) -> Self {
        Self {
            binding,
            kind: ComputeBindingKind::StorageBuffer,
            name: None,
            sampler: None,
            written_by_the_shader: true,
        }
    }

    pub const fn uniform_buffer(binding: u32) -> Self {
        Self {
            binding,
            kind: ComputeBindingKind::UniformBuffer,
            name: None,
            sampler: None,
            written_by_the_shader: true,
        }
    }

    pub const fn sampled_texture(binding: u32) -> Self {
        Self {
            binding,
            kind: ComputeBindingKind::SampledTexture,
            name: None,
            sampler: None,
            written_by_the_shader: true,
        }
    }

    pub const fn sampled_image(binding: u32) -> Self {
        Self {
            binding,
            kind: ComputeBindingKind::SampledImage,
            name: None,
            sampler: None,
            written_by_the_shader: true,
        }
    }

    pub const fn storage_image(binding: u32) -> Self {
        Self {
            binding,
            kind: ComputeBindingKind::StorageImage,
            name: None,
            sampler: None,
            written_by_the_shader: true,
        }
    }

    pub const fn acceleration_structure(binding: u32) -> Self {
        Self {
            binding,
            kind: ComputeBindingKind::AccelerationStructure,
            name: None,
            sampler: None,
            written_by_the_shader: false,
        }
    }

    /// Assert the shader's spelling of this binding as well as its slot.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<Cow<'static, str>>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sample this binding's texture with `sampler`.
    #[must_use]
    pub const fn with_sampler(mut self, sampler: SamplerDescriptor) -> Self {
        self.sampler = Some(sampler);
        self
    }

    /// Whether the shader may write the binding's resource.
    pub fn written_by_the_shader(&self) -> bool {
        self.written_by_the_shader
    }
}

/// Compute-kernel descriptor: SPIR-V bytecode + binding layout + push-constant size.
///
/// Pass to `GpuContext::create_compute_kernel` (or `VulkanComputeKernel::new`).
/// The RHI reflects the SPIR-V on creation, validates that `bindings` matches
/// the shader's declared descriptor set, and rejects mismatches loudly.
#[derive(Debug, Clone)]
pub struct ComputeKernelDescriptor<'a> {
    /// Human-readable label used in error messages and tracing.
    pub label: &'a str,
    /// Compiled SPIR-V bytecode for the compute shader.
    pub spv: &'a [u8],
    /// Name of the shader's entry point — the function the pipeline stage is
    /// built against, and the name the module's `OpEntryPoint` carries.
    pub entry_point: &'a str,
    /// Binding declarations for descriptor set 0.
    pub bindings: &'a [ComputeBindingSpec],
    /// Push-constant range size in bytes; 0 if the shader uses no push constants.
    pub push_constant_size: u32,
    /// The specialization constants baked into the pipeline. A constant the
    /// shader declares and this leaves out keeps the shader's default.
    pub specialization_constants: &'a [ShaderSpecializationConstant],
}

/// Derive a binding declaration and push-constant size directly from a SPIR-V
/// blob, with no caller-provided descriptor.
///
/// Used by the escalate-IPC `RegisterComputeKernel` path: a subprocess sends
/// only the SPIR-V (plus push-constant bytes at dispatch time) and the host
/// derives the descriptor shape from reflection alone. Keeps the wire format
/// minimal and the binding-shape source-of-truth in the shader.
///
/// Rejects any descriptor set other than set 0, matching
/// `VulkanComputeKernel`'s contract.
///
/// Every derived spec carries the shader's own name for its binding. A blob
/// whose `OpName` decorations were stripped is rejected here rather than at
/// dispatch: bindings are resolved by name in one spelling for both
/// languages, so an unnamed binding cannot be bound at all.
pub fn derive_bindings_from_spirv(spv: &[u8]) -> Result<(Vec<ComputeBindingSpec>, u32)> {
    let reflection = reflect_spirv_without_what_rspirv_refuses(spv)
        .map_err(|e| Error::GpuError(format!("Failed to reflect SPIR-V: {e:?}")))?;
    refuse_an_array_sized_by_a_specialization_constant("Compute kernel", &reflection.0)?;

    let sets = reflection.get_descriptor_sets().map_err(|e| {
        Error::GpuError(format!(
            "Failed to extract descriptor sets from SPIR-V: {e:?}"
        ))
    })?;

    refuse_a_descriptor_set_other_than_set_0("Compute kernel", None::<&str>, sets.keys().copied())?;

    let mut bindings: Vec<ComputeBindingSpec> = Vec::new();
    if let Some(set0) = sets.get(&0) {
        let mut entries: Vec<(u32, RDescriptorType, String)> = set0
            .iter()
            .map(|(b, info)| (*b, info.ty, info.name.clone()))
            .collect();
        // Stable order — declaration-order convenience for callers.
        entries.sort_by_key(|(b, _, _)| *b);
        for (binding, ty, name) in entries {
            let kind = spirv_type_to_kind(ty).ok_or_else(|| {
                Error::GpuError(format!(
                    "SPIR-V binding {binding} has unsupported descriptor type {ty:?}"
                ))
            })?;
            if name.is_empty() {
                return Err(Error::GpuError(format!(
                    "SPIR-V binding {binding} ({kind:?}) carries no name — its OpName \
                     decorations were stripped, and bindings are resolved by name. Compile \
                     it with its names kept, or pass the shader's Slang source, which the \
                     engine compiles with them"
                )));
            }
            bindings.push(ComputeBindingSpec {
                binding,
                kind,
                name: Some(Cow::Owned(name)),
                sampler: None,
                written_by_the_shader: true,
            });
        }
    }

    let push_size = reflection
        .get_push_constant_range()
        .map_err(|e| {
            Error::GpuError(format!(
                "Failed to read push-constant range from SPIR-V: {e:?}"
            ))
        })?
        .map(|info| info.size)
        .unwrap_or(0);

    Ok((bindings, push_size))
}

fn spirv_type_to_kind(ty: RDescriptorType) -> Option<ComputeBindingKind> {
    match ty {
        RDescriptorType::STORAGE_BUFFER => Some(ComputeBindingKind::StorageBuffer),
        RDescriptorType::UNIFORM_BUFFER => Some(ComputeBindingKind::UniformBuffer),
        RDescriptorType::COMBINED_IMAGE_SAMPLER => Some(ComputeBindingKind::SampledTexture),
        RDescriptorType::SAMPLED_IMAGE => Some(ComputeBindingKind::SampledImage),
        RDescriptorType::STORAGE_IMAGE => Some(ComputeBindingKind::StorageImage),
        RDescriptorType::ACCELERATION_STRUCTURE_KHR => {
            Some(ComputeBindingKind::AccelerationStructure)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::rhi::spirv_module_rewriting_for_tests::{
        add_a_local_size_id_execution_mode_to_spirv_module,
        move_binding_to_another_descriptor_set_in_spirv_module,
        pack_the_debug_source_strings_sign_extended_for_a_non_ascii_character,
        split_a_multi_byte_character_across_op_source_and_op_source_continued,
        strip_every_debug_name_from_spirv_module,
    };

    fn blend_spv(input_count: u32) -> &'static [u8] {
        match input_count {
            1 => include_bytes!(concat!(env!("OUT_DIR"), "/test_blend_1.spv")),
            2 => include_bytes!(concat!(env!("OUT_DIR"), "/test_blend_2.spv")),
            4 => include_bytes!(concat!(env!("OUT_DIR"), "/test_blend_4.spv")),
            8 => include_bytes!(concat!(env!("OUT_DIR"), "/test_blend_8.spv")),
            _ => panic!("test_blend SPIR-V variants are 1/2/4/8 only"),
        }
    }

    #[test]
    fn derives_storage_buffers_for_blend_shader() {
        for &n in &[1u32, 2, 4, 8] {
            let (bindings, push_size) =
                derive_bindings_from_spirv(blend_spv(n)).expect("derive bindings");
            assert_eq!(bindings.len(), n as usize + 1);
            for spec in &bindings {
                assert_eq!(spec.kind, ComputeBindingKind::StorageBuffer);
            }
            // Output sits at binding 8 in every variant.
            assert!(bindings.iter().any(|s| s.binding == 8));
            assert_eq!(push_size, 4);
        }
    }

    #[test]
    fn reflection_keeps_the_shaders_own_name_for_every_binding() {
        let (bindings, _) = derive_bindings_from_spirv(blend_spv(2)).expect("derive bindings");
        let named: Vec<(u32, &str)> = bindings
            .iter()
            .map(|spec| {
                (
                    spec.binding,
                    spec.name.as_deref().expect("every binding is named"),
                )
            })
            .collect();
        // The shader's variable names, not their buffer type names — `in0`
        // from `StructuredBuffer<uint> in0;`. This is the spelling a dispatch
        // binds against, so it is a contract, not an incidental.
        assert_eq!(named, vec![(0, "in0"), (1, "in1"), (8, "out_buf")]);
    }

    #[test]
    fn reflection_keeps_image_binding_names() {
        let spv: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/test_sampled_image.spv"));
        let (bindings, _) = derive_bindings_from_spirv(spv).expect("derive bindings");
        let named: Vec<(&str, ComputeBindingKind)> = bindings
            .iter()
            .map(|spec| (spec.name.as_deref().expect("named"), spec.kind))
            .collect();
        assert_eq!(
            named,
            vec![
                ("uImage", ComputeBindingKind::SampledImage),
                ("uOut", ComputeBindingKind::StorageImage),
            ]
        );
    }

    fn declared(name: &str, kind: ComputeBindingKind) -> ComputeBindingDeclaration {
        ComputeBindingDeclaration {
            name: name.to_string(),
            kind,
        }
    }

    #[test]
    fn a_declaration_matching_reflection_reconciles() {
        let (reflected, _) = derive_bindings_from_spirv(blend_spv(2)).expect("derive");
        reconcile_compute_binding_declarations(
            &[
                declared("in0", ComputeBindingKind::StorageBuffer),
                declared("in1", ComputeBindingKind::StorageBuffer),
                declared("out_buf", ComputeBindingKind::StorageBuffer),
            ],
            &reflected,
        )
        .expect("a complete, correctly-kinded declaration");
    }

    #[test]
    fn an_empty_declaration_asserts_nothing_and_reconciles() {
        let (reflected, _) = derive_bindings_from_spirv(blend_spv(2)).expect("derive");
        reconcile_compute_binding_declarations(&[], &reflected)
            .expect("no declaration means the reflected shape stands alone");
    }

    #[test]
    fn declaring_a_name_the_shader_lacks_is_refused_naming_the_shaders_bindings() {
        let (reflected, _) = derive_bindings_from_spirv(blend_spv(2)).expect("derive");
        let err = reconcile_compute_binding_declarations(
            &[declared(
                "sharpen_amount",
                ComputeBindingKind::StorageBuffer,
            )],
            &reflected,
        )
        .expect_err("an undeclared name must be refused");
        let msg = format!("{err}");
        assert!(msg.contains("`sharpen_amount`"), "{msg}");
        assert!(
            msg.contains("`in0`, `in1`, `out_buf`"),
            "must name the shader's own bindings: {msg}"
        );
    }

    #[test]
    fn declaring_a_kind_reflection_disagrees_with_is_refused() {
        let (reflected, _) = derive_bindings_from_spirv(blend_spv(2)).expect("derive");
        let err = reconcile_compute_binding_declarations(
            &[
                declared("in0", ComputeBindingKind::StorageImage),
                declared("in1", ComputeBindingKind::StorageBuffer),
                declared("out_buf", ComputeBindingKind::StorageBuffer),
            ],
            &reflected,
        )
        .expect_err("a kind disagreement must be refused");
        let msg = format!("{err}");
        assert!(
            msg.contains("`in0`") && msg.contains("StorageImage") && msg.contains("StorageBuffer"),
            "must name the binding and both kinds: {msg}"
        );
    }

    #[test]
    fn leaving_a_shader_binding_undeclared_is_refused() {
        let (reflected, _) = derive_bindings_from_spirv(blend_spv(2)).expect("derive");
        let err = reconcile_compute_binding_declarations(
            &[
                declared("in0", ComputeBindingKind::StorageBuffer),
                declared("in1", ComputeBindingKind::StorageBuffer),
            ],
            &reflected,
        )
        .expect_err("a partial declaration must be refused");
        let msg = format!("{err}");
        assert!(
            msg.contains("`out_buf`") && msg.contains("undeclared"),
            "must name the binding left out: {msg}"
        );
    }

    #[test]
    fn name_stripped_spirv_is_refused_at_construction() {
        // An optimized compile without debug info can strip every OpName. Such a blob can reach
        // the engine only through the pre-compiled-SPIR-V escape hatch, and
        // it cannot be bound by name at all — so it fails here, at
        // construction, rather than confusingly at first dispatch.
        let stripped = strip_every_debug_name_from_spirv_module(blend_spv(2));
        let err = derive_bindings_from_spirv(&stripped)
            .expect_err("a name-stripped blob must be refused");
        let msg = format!("{err}");
        assert!(
            msg.contains("carries no name") && msg.contains("Slang source"),
            "the refusal must name the cause and the fix, got: {msg}"
        );
    }

    #[test]
    fn sampled_image_spec_round_trips_kind() {
        let spec = ComputeBindingSpec::sampled_image(7);
        assert_eq!(spec.binding, 7);
        assert_eq!(spec.kind, ComputeBindingKind::SampledImage);
        // Lock the kind→SPIR-V descriptor type mapping: SAMPLED_IMAGE
        // must reflect back to `ComputeBindingKind::SampledImage` and
        // must NOT be conflated with COMBINED_IMAGE_SAMPLER / SampledTexture.
        assert_eq!(
            spirv_type_to_kind(RDescriptorType::SAMPLED_IMAGE),
            Some(ComputeBindingKind::SampledImage)
        );
        assert_ne!(
            spirv_type_to_kind(RDescriptorType::COMBINED_IMAGE_SAMPLER),
            Some(ComputeBindingKind::SampledImage),
        );
    }

    #[test]
    fn a_shader_whose_only_set_is_not_set_0_is_refused_at_derive() {
        let moved_to_set_1 =
            move_binding_to_another_descriptor_set_in_spirv_module(blend_spv(2), 0, 1);
        let message = match derive_bindings_from_spirv(&moved_to_set_1) {
            Ok((derived, _)) => panic!(
                "a binding outside set 0 cannot be bound, so it cannot be dropped in silence; \
                 derive returned {} binding(s)",
                derived.len()
            ),
            Err(refusal) => refusal.to_string(),
        };
        assert!(
            message.contains("only descriptor set 0 is supported") && message.contains('1'),
            "the refusal must name the unsupported set: {message}"
        );
    }

    /// The bindings a module reflects to, after asserting `rspirv` alone
    /// refuses it, so the engine's own reflection is what reads it.
    fn bindings_of_a_module_rspirv_refuses(spirv: &[u8]) -> (Vec<ComputeBindingSpec>, u32) {
        assert!(
            rspirv_reflect::Reflection::new_from_spirv(spirv).is_err(),
            "rspirv refuses the rewritten module"
        );
        derive_bindings_from_spirv(spirv).expect("the module reflects without its debug strings")
    }

    /// Mental revert: reflect with `Reflection::new_from_spirv` directly and
    /// each module is refused with `DecodeStringFailed`.
    #[test]
    fn a_module_whose_debug_strings_pack_a_non_ascii_character_sign_extended_reflects_the_same_bindings()
     {
        let built_module_bindings =
            derive_bindings_from_spirv(blend_spv(2)).expect("the built module reflects");
        let packed_sign_extended =
            pack_the_debug_source_strings_sign_extended_for_a_non_ascii_character(blend_spv(2));
        assert_eq!(
            bindings_of_a_module_rspirv_refuses(&packed_sign_extended),
            built_module_bindings
        );
        assert_eq!(
            bindings_of_a_module_rspirv_refuses(
                &split_a_multi_byte_character_across_op_source_and_op_source_continued(blend_spv(
                    2
                ))
            ),
            built_module_bindings
        );
    }

    /// Mental revert: drop `OP_EXECUTION_MODE_ID` from the reflection rewrite
    /// and the module is refused with `DetachedInstruction`.
    #[test]
    fn a_module_with_a_local_size_id_execution_mode_reflects_the_same_bindings() {
        assert_eq!(
            bindings_of_a_module_rspirv_refuses(
                &add_a_local_size_id_execution_mode_to_spirv_module(blend_spv(2))
            ),
            derive_bindings_from_spirv(blend_spv(2)).expect("the built module reflects")
        );
    }

    #[test]
    fn rejects_truncated_spirv() {
        let err = derive_bindings_from_spirv(&[0u8; 7]).expect_err("expected failure");
        let msg = format!("{err}");
        assert!(
            msg.contains("Failed to reflect SPIR-V"),
            "expected reflect error, got: {msg}"
        );
    }
}
