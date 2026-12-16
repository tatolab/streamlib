// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which storage buffers a shader declares it never writes, read from its own
//! SPIR-V: a buffer variable decorated `NonWritable`, as Slang decorates a
//! `StructuredBuffer`, or one whose block decorates every member
//! `NonWritable`, as GLSL decorates a `readonly buffer`. A shader that writes
//! none of a buffer's members but declares it writable, as a
//! `RWStructuredBuffer` it only reads, is taken at its word.

use std::collections::{BTreeSet, HashMap, HashSet};

use rspirv_reflect::rspirv::dr::{Instruction, Module, Operand};
use rspirv_reflect::spirv::{Decoration, Op, StorageClass};

/// The binding of each storage buffer `module` declares in descriptor set 0
/// that its SPIR-V decorates as never written.
pub(crate) fn storage_buffers_declared_never_written_in_set_0(module: &Module) -> BTreeSet<u32> {
    let decorations = BufferDecorations::of(module);
    let types: HashMap<u32, &Instruction> = module
        .types_global_values
        .iter()
        .filter_map(|instruction| Some((instruction.result_id?, instruction)))
        .collect();
    let mut never_written = BTreeSet::new();
    for variable in module
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
    {
        let Some(id) = variable.result_id else {
            continue;
        };
        let storage_class = match variable.operands.first() {
            Some(Operand::StorageClass(storage_class)) => *storage_class,
            _ => continue,
        };
        let Some(block) = variable
            .result_type
            .and_then(|pointer| block_behind_the_pointer(&types, pointer))
        else {
            continue;
        };
        // A storage buffer is a `StorageBuffer` block, or, in SPIR-V before
        // 1.3, a `Uniform` one decorated `BufferBlock`.
        let is_a_storage_buffer = match storage_class {
            StorageClass::StorageBuffer => true,
            StorageClass::Uniform => decorations.buffer_block.contains(&block),
            _ => false,
        };
        if !is_a_storage_buffer || decorations.descriptor_set.get(&id).copied().unwrap_or(0) != 0 {
            continue;
        }
        let Some(&binding) = decorations.binding.get(&id) else {
            continue;
        };
        if decorations.non_writable.contains(&id)
            || decorations.every_member_is_non_writable(&types, block)
        {
            never_written.insert(binding);
        }
    }
    never_written
}

/// The block a pointer type points to, through an array of blocks when the
/// binding is an array.
fn block_behind_the_pointer(types: &HashMap<u32, &Instruction>, pointer: u32) -> Option<u32> {
    let pointer_type = types.get(&pointer)?;
    if pointer_type.class.opcode != Op::TypePointer {
        return None;
    }
    let mut pointee = match pointer_type.operands.get(1) {
        Some(Operand::IdRef(pointee)) => *pointee,
        _ => return None,
    };
    loop {
        let pointee_type = types.get(&pointee)?;
        match pointee_type.class.opcode {
            Op::TypeStruct => return Some(pointee),
            Op::TypeArray | Op::TypeRuntimeArray => match pointee_type.operands.first() {
                Some(Operand::IdRef(element)) => pointee = *element,
                _ => return None,
            },
            _ => return None,
        }
    }
}

/// The decorations of one module a storage buffer's writability is read from.
#[derive(Default)]
struct BufferDecorations {
    descriptor_set: HashMap<u32, u32>,
    binding: HashMap<u32, u32>,
    non_writable: HashSet<u32>,
    buffer_block: HashSet<u32>,
    non_writable_members: HashSet<(u32, u32)>,
}

impl BufferDecorations {
    fn of(module: &Module) -> Self {
        let mut decorations = Self::default();
        for annotation in &module.annotations {
            match (annotation.class.opcode, annotation.operands.as_slice()) {
                (
                    Op::Decorate,
                    [
                        Operand::IdRef(id),
                        Operand::Decoration(decoration),
                        rest @ ..,
                    ],
                ) => match (decoration, rest.first()) {
                    (Decoration::DescriptorSet, Some(Operand::LiteralBit32(set))) => {
                        decorations.descriptor_set.insert(*id, *set);
                    }
                    (Decoration::Binding, Some(Operand::LiteralBit32(binding))) => {
                        decorations.binding.insert(*id, *binding);
                    }
                    (Decoration::NonWritable, _) => {
                        decorations.non_writable.insert(*id);
                    }
                    (Decoration::BufferBlock, _) => {
                        decorations.buffer_block.insert(*id);
                    }
                    _ => {}
                },
                (
                    Op::MemberDecorate,
                    [
                        Operand::IdRef(id),
                        Operand::LiteralBit32(member),
                        Operand::Decoration(Decoration::NonWritable),
                        ..,
                    ],
                ) => {
                    decorations.non_writable_members.insert((*id, *member));
                }
                _ => {}
            }
        }
        decorations
    }

    /// Whether `block` has at least one member and decorates each
    /// `NonWritable`.
    fn every_member_is_non_writable(&self, types: &HashMap<u32, &Instruction>, block: u32) -> bool {
        let member_count = types
            .get(&block)
            .map_or(0, |block_type| block_type.operands.len());
        member_count > 0
            && (0..member_count as u32)
                .all(|member| self.non_writable_members.contains(&(block, member)))
    }
}
