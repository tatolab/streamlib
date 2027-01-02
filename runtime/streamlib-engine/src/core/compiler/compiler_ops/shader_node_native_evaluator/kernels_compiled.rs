// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A shader node kernel compiled, by the evaluator that runs it or ahead of one, so the frame
//! that first runs it compiles nothing.

use std::sync::Arc;

use crate::core::compiler::compiler_ops::shader_node_island_program::{
    ShaderNodeIslandKernel, ShaderNodeKernelSource,
};
use crate::core::context::GpuContext;
use crate::core::error::{Error, Result};
use crate::core::rhi::{ComputeBindingDeclaration, ShaderCompilationTargetStage};

/// A shader node kernel's SPIR-V, and the bindings it kept.
pub(super) struct CompiledShaderNodeKernel {
    pub(super) spirv: Arc<[u8]>,
    pub(super) bindings: Vec<ComputeBindingDeclaration>,
}

/// Compile `source`, or take what `gpu` compiled of it before.
pub(super) fn compile_a_shader_node_kernel(
    gpu: &GpuContext,
    source: &ShaderNodeKernelSource,
) -> Result<CompiledShaderNodeKernel> {
    let spirv = gpu
        .compile_slang_shader_source_to_spirv(
            &source.slang_source,
            ShaderCompilationTargetStage::Compute,
            &source.entry_point,
            &source.entry_point,
        )
        .map_err(|refusal| {
            Error::GpuError(format!(
                "the Slang source of {} does not compile: {refusal}",
                source.member_names.join(", ")
            ))
        })?;
    let bindings = ShaderNodeIslandKernel::declared_bindings_the_compiled_kernel_kept(
        &source.image_argument_backings,
        &crate::core::rhi::derive_bindings_from_spirv(&spirv)?.0,
    );
    Ok(CompiledShaderNodeKernel { spirv, bindings })
}

/// Shader node kernels compiled before any evaluator runs them, kept built until this is dropped
/// for each evaluator that runs one to take.
pub(crate) struct ShaderNodeKernelsPrepared {
    gpu: GpuContext,
    kernel_ids: Vec<String>,
}

impl ShaderNodeKernelsPrepared {
    /// Compile and build each kernel of `sources`. One that does not compile is logged and left
    /// to its evaluator, which refuses it on its node.
    pub(crate) fn of_the_sources(gpu: &GpuContext, sources: &[ShaderNodeKernelSource]) -> Self {
        let kernel_ids = sources
            .iter()
            .filter_map(|source| {
                let built = compile_a_shader_node_kernel(gpu, source).and_then(|compiled| {
                    gpu.create_or_reuse_compute_kernel(
                        &compiled.spirv,
                        source.push_constant_byte_len,
                        &compiled.bindings,
                        &source.entry_point,
                        &[],
                    )
                });
                match built {
                    Ok((kernel_id, _)) => Some(kernel_id),
                    Err(refusal) => {
                        tracing::warn!(%refusal, "a shader node kernel was not prepared");
                        None
                    }
                }
            })
            .collect();
        Self {
            gpu: gpu.clone(),
            kernel_ids,
        }
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.kernel_ids.len()
    }
}

impl Drop for ShaderNodeKernelsPrepared {
    fn drop(&mut self) {
        for kernel_id in &self.kernel_ids {
            self.gpu.release_compute_kernel(kernel_id);
        }
    }
}
