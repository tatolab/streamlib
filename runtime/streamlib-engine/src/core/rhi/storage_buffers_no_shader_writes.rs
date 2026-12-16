// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which storage buffers a shader declares it never writes, read from its own
//! SPIR-V: a buffer variable decorated `NonWritable`, as Slang decorates a
//! `StructuredBuffer`, or one whose block decorates every member
//! `NonWritable`, as GLSL decorates a `readonly buffer`. A shader that writes
//! none of a buffer's members but declares it writable, as a
//! `RWStructuredBuffer` it only reads, is taken at its word, and so is a
//! binding two variables alias where either may be written.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use rspirv_reflect::rspirv::dr::{Module, Operand};
use rspirv_reflect::spirv::{Decoration, Op, StorageClass};

use super::spirv_set_0_variables::{SpirvVariablesInSet0, VariableInSet0};

/// The binding of each storage buffer `module` declares in descriptor set 0
/// whose every variable its SPIR-V decorates as never written.
pub(crate) fn storage_buffers_declared_never_written_in_set_0(module: &Module) -> BTreeSet<u32> {
    let variables = SpirvVariablesInSet0::of(module);
    let decorations = WritabilityDecorations::of(module);
    let mut every_variable_never_written_by_binding: BTreeMap<u32, bool> = BTreeMap::new();
    for variable in variables.variables() {
        let Some(block) = variables.block_of(variable) else {
            continue;
        };
        if !decorations.is_a_storage_buffer(variable, block) {
            continue;
        }
        let member_count = variables
            .global(block)
            .map_or(0, |block_type| block_type.operands.len());
        let never_written = decorations.non_writable.contains(&variable.id)
            || decorations.every_member_is_non_writable(block, member_count);
        *every_variable_never_written_by_binding
            .entry(variable.binding)
            .or_insert(true) &= never_written;
    }
    every_variable_never_written_by_binding
        .into_iter()
        .filter_map(|(binding, never_written)| never_written.then_some(binding))
        .collect()
}

/// The decorations of one module a storage buffer's writability is read from.
#[derive(Default)]
struct WritabilityDecorations {
    non_writable: HashSet<u32>,
    buffer_block: HashSet<u32>,
    non_writable_members: HashSet<(u32, u32)>,
}

impl WritabilityDecorations {
    fn of(module: &Module) -> Self {
        let mut decorations = Self::default();
        for annotation in &module.annotations {
            match (annotation.class.opcode, annotation.operands.as_slice()) {
                (Op::Decorate, [Operand::IdRef(id), Operand::Decoration(decoration), ..]) => {
                    match decoration {
                        Decoration::NonWritable => {
                            decorations.non_writable.insert(*id);
                        }
                        Decoration::BufferBlock => {
                            decorations.buffer_block.insert(*id);
                        }
                        _ => {}
                    }
                }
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

    /// Whether `variable`, pointing to `block`, is a storage buffer: a
    /// `StorageBuffer` block, or, in SPIR-V before 1.3, a `Uniform` one
    /// decorated `BufferBlock`.
    fn is_a_storage_buffer(&self, variable: &VariableInSet0, block: u32) -> bool {
        match variable.storage_class {
            StorageClass::StorageBuffer => true,
            StorageClass::Uniform => self.buffer_block.contains(&block),
            _ => false,
        }
    }

    /// Whether `block`, of `member_count` members, has at least one and
    /// decorates each `NonWritable`.
    fn every_member_is_non_writable(&self, block: u32, member_count: usize) -> bool {
        member_count > 0
            && (0..member_count as u32)
                .all(|member| self.non_writable_members.contains(&(block, member)))
    }
}
