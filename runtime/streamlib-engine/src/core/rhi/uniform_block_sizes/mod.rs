// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How many bytes each uniform buffer a shader declares holds, read from the
//! layout its own SPIR-V decorates: each member's `Offset`, each array's
//! `ArrayStride` and each matrix member's `MatrixStride`. A draw that fills a
//! uniform buffer with fewer bytes than this would leave the shader reading
//! past them.

use std::collections::{BTreeMap, HashMap};

use rspirv_reflect::rspirv::dr::{Instruction, Module, Operand};
use rspirv_reflect::spirv::{Decoration, Op, StorageClass};

use super::kernel_binding_names::reflect_spirv_without_what_rspirv_refuses;
use crate::core::error::{Error, Result};

/// The size in bytes of each uniform buffer `spirv` declares in descriptor set
/// 0, by its binding number.
pub(crate) fn uniform_block_sizes(spirv: &[u8]) -> Result<BTreeMap<u32, u32>> {
    let reflection = reflect_spirv_without_what_rspirv_refuses(spirv).map_err(|e| {
        Error::GpuError(format!(
            "failed to read SPIR-V for its uniform buffers: {e:?}"
        ))
    })?;
    let layout = DecoratedLayout::of(&reflection.0);
    let mut sizes = BTreeMap::new();
    for variable in reflection
        .0
        .types_global_values
        .iter()
        .filter(|instruction| {
            instruction.class.opcode == Op::Variable
                && matches!(
                    instruction.operands.first(),
                    Some(Operand::StorageClass(StorageClass::Uniform))
                )
        })
    {
        let Some(id) = variable.result_id else {
            continue;
        };
        if layout.descriptor_set.get(&id).copied().unwrap_or(0) != 0 {
            continue;
        }
        let Some(&binding) = layout.binding.get(&id) else {
            continue;
        };
        let pointee = variable
            .result_type
            .and_then(|pointer| layout.types.get(&pointer))
            .and_then(|pointer| match pointer.operands.get(1) {
                Some(Operand::IdRef(pointee)) => Some(*pointee),
                _ => None,
            })
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "uniform buffer at binding {binding} is not declared through a pointer to its block"
                ))
            })?;
        sizes.insert(binding, layout.size_of(pointee, None)?);
    }
    Ok(sizes)
}

/// The decorations and types of one module that its uniform blocks' layout is
/// read from.
struct DecoratedLayout<'module> {
    types: HashMap<u32, &'module Instruction>,
    descriptor_set: HashMap<u32, u32>,
    binding: HashMap<u32, u32>,
    array_stride: HashMap<u32, u32>,
    member_offset: HashMap<(u32, u32), u32>,
    member_matrix_stride: HashMap<(u32, u32), u32>,
}

impl<'module> DecoratedLayout<'module> {
    fn of(module: &'module Module) -> Self {
        let mut layout = Self {
            types: module
                .types_global_values
                .iter()
                .filter_map(|instruction| Some((instruction.result_id?, instruction)))
                .collect(),
            descriptor_set: HashMap::new(),
            binding: HashMap::new(),
            array_stride: HashMap::new(),
            member_offset: HashMap::new(),
            member_matrix_stride: HashMap::new(),
        };
        for annotation in &module.annotations {
            match (annotation.class.opcode, annotation.operands.as_slice()) {
                (
                    Op::Decorate,
                    [
                        Operand::IdRef(id),
                        Operand::Decoration(decoration),
                        Operand::LiteralBit32(value),
                        ..,
                    ],
                ) => {
                    let map = match decoration {
                        Decoration::DescriptorSet => &mut layout.descriptor_set,
                        Decoration::Binding => &mut layout.binding,
                        Decoration::ArrayStride => &mut layout.array_stride,
                        _ => continue,
                    };
                    map.insert(*id, *value);
                }
                (
                    Op::MemberDecorate,
                    [
                        Operand::IdRef(id),
                        Operand::LiteralBit32(member),
                        Operand::Decoration(decoration),
                        Operand::LiteralBit32(value),
                        ..,
                    ],
                ) => {
                    let map = match decoration {
                        Decoration::Offset => &mut layout.member_offset,
                        Decoration::MatrixStride => &mut layout.member_matrix_stride,
                        _ => continue,
                    };
                    map.insert((*id, *member), *value);
                }
                _ => {}
            }
        }
        layout
    }

    /// `count` elements of `each` bytes, refused past what a `u32` counts.
    fn spanning(&self, id: u32, each: u32, count: u32) -> Result<u32> {
        each.checked_mul(count).ok_or_else(|| Self::too_large(id))
    }

    fn too_large(id: u32) -> Error {
        Error::GpuError(format!(
            "uniform buffer type %{id} spans more than u32::MAX bytes"
        ))
    }

    /// The bytes the type `id` spans, a matrix with `matrix_stride` between its
    /// columns where its member declares one.
    fn size_of(&self, id: u32, matrix_stride: Option<u32>) -> Result<u32> {
        let instruction = self.types.get(&id).ok_or_else(|| {
            Error::GpuError(format!(
                "uniform buffer names type %{id}, which the module does not declare"
            ))
        })?;
        let operand_id = |index: usize| match instruction.operands.get(index) {
            Some(Operand::IdRef(id)) => Ok(*id),
            _ => Err(Error::GpuError(format!(
                "uniform buffer type %{id} is missing its operand {index}"
            ))),
        };
        let literal = |index: usize| match instruction.operands.get(index) {
            Some(Operand::LiteralBit32(value)) => Ok(*value),
            _ => Err(Error::GpuError(format!(
                "uniform buffer type %{id} is missing its literal {index}"
            ))),
        };
        match instruction.class.opcode {
            Op::TypeInt | Op::TypeFloat => Ok(literal(0)? / 8),
            // A shader's bool in a uniform block is held as 32 bits.
            Op::TypeBool => Ok(4),
            Op::TypeVector => self.spanning(id, self.size_of(operand_id(0)?, None)?, literal(1)?),
            Op::TypeMatrix => {
                let columns = literal(1)?;
                match matrix_stride {
                    Some(stride) => self.spanning(id, stride, columns),
                    None => self.spanning(id, self.size_of(operand_id(0)?, None)?, columns),
                }
            }
            Op::TypeArray => {
                let length_id = operand_id(1)?;
                let length = match self
                    .types
                    .get(&length_id)
                    .map(|constant| constant.operands.as_slice())
                {
                    Some([Operand::LiteralBit32(length), ..]) => *length,
                    _ => {
                        return Err(Error::GpuError(format!(
                            "uniform buffer array %{id} has no constant length"
                        )));
                    }
                };
                let stride = match self.array_stride.get(&id) {
                    Some(stride) => *stride,
                    None => self.size_of(operand_id(0)?, matrix_stride)?,
                };
                self.spanning(id, stride, length)
            }
            Op::TypeRuntimeArray => Ok(0),
            Op::TypeStruct => {
                let mut end = 0;
                for member in 0..instruction.operands.len() {
                    let member_index = member as u32;
                    let offset = self
                        .member_offset
                        .get(&(id, member_index))
                        .copied()
                        .unwrap_or(end);
                    let stride = self.member_matrix_stride.get(&(id, member_index)).copied();
                    let member_end = offset
                        .checked_add(self.size_of(operand_id(member)?, stride)?)
                        .ok_or_else(|| Self::too_large(id))?;
                    end = end.max(member_end);
                }
                Ok(end)
            }
            other => Err(Error::GpuError(format!(
                "uniform buffer holds a {other:?}, which has no size a draw can fill"
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
