// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The variables a shader module declares in descriptor set 0, read from its
//! own SPIR-V: each one's binding, storage class and the type its pointer
//! points to, with the module's global types to follow that type through.
//! What a reader needs of a variable beyond that, its block's layout or
//! whether it is written, it reads from the module's decorations itself.

use std::collections::HashMap;

use rspirv_reflect::rspirv::dr::{Instruction, Module, Operand};
use rspirv_reflect::spirv::{Decoration, Op, StorageClass};

/// One variable a module declares in descriptor set 0.
pub(crate) struct VariableInSet0 {
    pub(crate) id: u32,
    pub(crate) binding: u32,
    pub(crate) storage_class: StorageClass,
    /// The type the variable's pointer points to; `None` for a variable
    /// whose type is no pointer the module declares.
    pub(crate) pointee: Option<u32>,
}

/// One module's global types, and the variables it declares in descriptor
/// set 0.
pub(crate) struct SpirvVariablesInSet0<'module> {
    types: HashMap<u32, &'module Instruction>,
    variables: Vec<VariableInSet0>,
}

impl<'module> SpirvVariablesInSet0<'module> {
    /// Every variable `module` declares in descriptor set 0 with a binding,
    /// a variable decorated with no descriptor set taken as one in set 0.
    pub(crate) fn of(module: &'module Module) -> Self {
        let types: HashMap<u32, &Instruction> = module
            .types_global_values
            .iter()
            .filter_map(|instruction| Some((instruction.result_id?, instruction)))
            .collect();
        let mut descriptor_set: HashMap<u32, u32> = HashMap::new();
        let mut binding: HashMap<u32, u32> = HashMap::new();
        for annotation in &module.annotations {
            if let (
                Op::Decorate,
                [
                    Operand::IdRef(id),
                    Operand::Decoration(decoration),
                    Operand::LiteralBit32(value),
                    ..,
                ],
            ) = (annotation.class.opcode, annotation.operands.as_slice())
            {
                match decoration {
                    Decoration::DescriptorSet => {
                        descriptor_set.insert(*id, *value);
                    }
                    Decoration::Binding => {
                        binding.insert(*id, *value);
                    }
                    _ => {}
                }
            }
        }
        let variables = module
            .types_global_values
            .iter()
            .filter(|instruction| instruction.class.opcode == Op::Variable)
            .filter_map(|variable| {
                let id = variable.result_id?;
                let Some(Operand::StorageClass(storage_class)) = variable.operands.first() else {
                    return None;
                };
                if descriptor_set.get(&id).copied().unwrap_or(0) != 0 {
                    return None;
                }
                let pointee = variable
                    .result_type
                    .and_then(|pointer| types.get(&pointer))
                    .filter(|pointer| pointer.class.opcode == Op::TypePointer)
                    .and_then(|pointer| match pointer.operands.get(1) {
                        Some(Operand::IdRef(pointee)) => Some(*pointee),
                        _ => None,
                    });
                Some(VariableInSet0 {
                    id,
                    binding: *binding.get(&id)?,
                    storage_class: *storage_class,
                    pointee,
                })
            })
            .collect();
        Self { types, variables }
    }

    /// Every variable the module declares in descriptor set 0.
    pub(crate) fn variables(&self) -> &[VariableInSet0] {
        &self.variables
    }

    /// The module's global type or constant `id`.
    pub(crate) fn global(&self, id: u32) -> Option<&'module Instruction> {
        self.types.get(&id).copied()
    }

    /// The block `variable` points to, through an array of blocks when the
    /// binding is an array.
    pub(crate) fn block_of(&self, variable: &VariableInSet0) -> Option<u32> {
        let mut pointee = variable.pointee?;
        loop {
            let pointee_type = self.global(pointee)?;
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
}
