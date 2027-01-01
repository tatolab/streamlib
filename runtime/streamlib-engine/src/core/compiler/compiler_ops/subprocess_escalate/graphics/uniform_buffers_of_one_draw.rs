// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bytes each uniform buffer of a draw is filled with.

use super::super::hex_encoded_wire_bytes::decode_hex;
use super::super::pass_lists::UniformBufferBytesForOneTick;
use super::uniform_buffer_patched_at::patched_for_one_tick;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestDrawPassUniformBuffer;
use crate::core::context::pass_declaration::UniformBufferFill;
use crate::core::error::{Error, Result};
use crate::core::rhi::{
    GraphicsBindingKind, GraphicsBindingSpec, quote_declared_shader_binding_names,
};
use crate::vulkan::rhi::VulkanGraphicsKernel;

/// The bytes of each uniform buffer `kernel` declares, from `supplied`: one
/// for each, named as the shaders name it, at least the bytes they lay it out
/// over, and none the shaders do not declare.
pub(super) fn uniform_buffers_of_one_draw(
    kernel: &VulkanGraphicsKernel,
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
pub(super) fn refusal_of_an_undeclared_uniform_buffer(
    supplied: &str,
    declared_specs: &[GraphicsBindingSpec],
) -> Error {
    let declared: Vec<&str> = uniform_buffers_declared(declared_specs)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    Error::GpuError(format!(
        "{supplied} is not one this kernel declares; it declares {}",
        quote_declared_shader_binding_names(&declared)
    ))
}

/// The name and binding of each uniform buffer `declared_specs` declares.
pub(super) fn uniform_buffers_declared(declared_specs: &[GraphicsBindingSpec]) -> Vec<(&str, u32)> {
    declared_specs
        .iter()
        .filter(|spec| spec.kind == GraphicsBindingKind::UniformBuffer)
        .filter_map(|spec| Some((spec.name.as_deref()?, spec.binding)))
        .collect()
}

/// The uniform buffers a draw of `kernel`, which declares `declared_specs`,
/// runs with for one tick: each of `resolved_with`, or the one of `values` at its binding in its place, each
/// copied once; refused for a binding the kernel declares no uniform buffer
/// at, for one filled twice, and for bytes short of the layout the shaders
/// declare.
pub(super) fn uniform_buffers_for_one_tick(
    kernel: &VulkanGraphicsKernel,
    declared_specs: &[GraphicsBindingSpec],
    resolved_with: &[UniformBufferFill],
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
        if !resolved_with
            .iter()
            .any(|fill| fill.binding == value.binding)
        {
            return Err(refusal_of_an_undeclared_uniform_buffer(
                &format!("the uniform buffer at binding {}", value.binding),
                declared_specs,
            ));
        }
        if value.patched_at_offsets.is_none() {
            kernel.refuse_a_short_uniform_fill(value.binding, value.bytes.len())?;
        }
    }
    resolved_with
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
