// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A shader that traces rays inline, rewritten to count them: each ray query it starts first adds
//! one to a number in a storage buffer of its own descriptor set. The rewriting is of the module's
//! words, so whatever else the module holds is kept as it is.

use rspirv_reflect::spirv::{Decoration, MemoryModel, Op, Scope, StorageClass};

use super::kernel_binding_names::SPIRV_HEADER_WORD_COUNT;

/// The descriptor set of the number the rays are counted in; a kernel's own bindings are all in
/// set 0.
pub(crate) const DESCRIPTOR_SET_OF_THE_RAY_COUNT: u32 = 1;
/// The storage buffer in that set, whose first word is the number.
pub(crate) const BINDING_OF_THE_RAY_COUNT: u32 = 0;

const VERSION_WORD: usize = 1;
const ID_BOUND_WORD: usize = 3;
/// The first version whose storage buffers have a storage class of their own.
const SPIRV_1_3: u32 = 0x0001_0300;
/// The first version whose entry points name every variable they use.
const SPIRV_1_4: u32 = 0x0001_0400;

/// `spirv` counting every ray query it starts. `None` for a module that starts none, that keeps
/// something in the count's descriptor set, or that is not SPIR-V 1.3 or later.
pub(crate) fn spirv_counting_the_rays_it_traces(spirv: &[u32]) -> Option<Vec<u32>> {
    let version = *spirv.get(VERSION_WORD).filter(|&&it| it >= SPIRV_1_3)?;
    let mut module = WhatTheCountIsAddedTo::read_from(spirv)?;
    let mut fresh_id = || {
        module.id_bound += 1;
        module.id_bound - 1
    };
    let count = TheCount {
        block: fresh_id(),
        pointer_to_the_block: fresh_id(),
        variable: fresh_id(),
        pointer_to_the_number: fresh_id(),
        zero: fresh_id(),
        one: fresh_id(),
        scope: fresh_id(),
    };
    let declared_already = module.unsigned_word;
    let unsigned_word = declared_already.unwrap_or_else(&mut fresh_id);

    let mut counting = spirv[..SPIRV_HEADER_WORD_COUNT].to_vec();
    for (at, op, instruction) in instructions_of(spirv) {
        if at == module.first_function_at {
            if declared_already.is_none() {
                push(&mut counting, Op::TypeInt, &[unsigned_word, 32, 0]);
            }
            count.declare(&mut counting, unsigned_word, module.scope_of_the_count);
        }
        if op == Op::RayQueryInitializeKHR as u32 {
            let [place, sum] = [module.id_bound, module.id_bound + 1];
            module.id_bound += 2;
            count.add_one(&mut counting, unsigned_word, place, sum);
        }
        let added_from = counting.len();
        counting.extend_from_slice(instruction);
        if op == Op::EntryPoint as u32 && version >= SPIRV_1_4 {
            counting.push(count.variable);
            counting[added_from] += 1 << 16;
        }
        if at == module.last_decoration_at {
            count.decorate(&mut counting);
        }
    }
    counting[ID_BOUND_WORD] = module.id_bound;
    Some(counting)
}

/// The places in a module the count is added at, and what of it the count uses.
struct WhatTheCountIsAddedTo {
    id_bound: u32,
    /// Its own 32-bit unsigned type, which a module declares once at most.
    unsigned_word: Option<u32>,
    scope_of_the_count: Scope,
    last_decoration_at: usize,
    first_function_at: usize,
}

impl WhatTheCountIsAddedTo {
    fn read_from(spirv: &[u32]) -> Option<Self> {
        let mut unsigned_word = None;
        let mut scope_of_the_count = Scope::Device;
        let mut last_decoration_at = None;
        let mut first_function_at = None;
        let mut traces_rays = false;
        for (at, op, instruction) in instructions_of(spirv) {
            match (op, &instruction[1..]) {
                (op, [_, model]) if op == Op::MemoryModel as u32 => {
                    // The Vulkan memory model takes device scope only with a feature of its own.
                    if *model == MemoryModel::Vulkan as u32 {
                        scope_of_the_count = Scope::QueueFamily;
                    }
                }
                (op, [id, 32, 0]) if op == Op::TypeInt as u32 => unsigned_word = Some(*id),
                (op, operands) if op == Op::Decorate as u32 => {
                    if let [_, decoration, DESCRIPTOR_SET_OF_THE_RAY_COUNT] = operands
                        && *decoration == Decoration::DescriptorSet as u32
                    {
                        return None;
                    }
                    last_decoration_at = Some(at);
                }
                (op, _) if op == Op::MemberDecorate as u32 => last_decoration_at = Some(at),
                (op, _) if op == Op::Function as u32 => {
                    first_function_at.get_or_insert(at);
                }
                (op, _) if op == Op::RayQueryInitializeKHR as u32 => traces_rays = true,
                _ => {}
            }
        }
        traces_rays.then_some(Self {
            id_bound: *spirv.get(ID_BOUND_WORD)?,
            unsigned_word,
            scope_of_the_count,
            last_decoration_at: last_decoration_at?,
            first_function_at: first_function_at?,
        })
    }
}

/// The ids of what the count is made of.
struct TheCount {
    block: u32,
    pointer_to_the_block: u32,
    variable: u32,
    pointer_to_the_number: u32,
    zero: u32,
    one: u32,
    scope: u32,
}

impl TheCount {
    fn decorate(&self, words: &mut Vec<u32>) {
        let decorations: [&[u32]; 3] = [
            &[self.block, Decoration::Block as u32],
            &[
                self.variable,
                Decoration::DescriptorSet as u32,
                DESCRIPTOR_SET_OF_THE_RAY_COUNT,
            ],
            &[
                self.variable,
                Decoration::Binding as u32,
                BINDING_OF_THE_RAY_COUNT,
            ],
        ];
        for decoration in decorations {
            push(words, Op::Decorate, decoration);
        }
        push(
            words,
            Op::MemberDecorate,
            &[self.block, 0, Decoration::Offset as u32, 0],
        );
    }

    fn declare(&self, words: &mut Vec<u32>, unsigned_word: u32, scope: Scope) {
        let in_a_storage_buffer = StorageClass::StorageBuffer as u32;
        push(words, Op::TypeStruct, &[self.block, unsigned_word]);
        for (pointer, to) in [
            (self.pointer_to_the_block, self.block),
            (self.pointer_to_the_number, unsigned_word),
        ] {
            push(words, Op::TypePointer, &[pointer, in_a_storage_buffer, to]);
        }
        push(
            words,
            Op::Variable,
            &[
                self.pointer_to_the_block,
                self.variable,
                in_a_storage_buffer,
            ],
        );
        for (constant, value) in [(self.zero, 0), (self.one, 1), (self.scope, scope as u32)] {
            push(words, Op::Constant, &[unsigned_word, constant, value]);
        }
    }

    /// Add one to the number, at `place`, which answers the `sum` nothing reads.
    fn add_one(&self, words: &mut Vec<u32>, unsigned_word: u32, place: u32, sum: u32) {
        push(
            words,
            Op::AccessChain,
            &[self.pointer_to_the_number, place, self.variable, self.zero],
        );
        push(
            words,
            Op::AtomicIAdd,
            // Its memory semantics are none, which is zero: it orders nothing else.
            &[unsigned_word, sum, place, self.scope, self.zero, self.one],
        );
    }
}

fn push(words: &mut Vec<u32>, op: Op, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | op as u32);
    words.extend_from_slice(operands);
}

/// Each instruction of `spirv` with the word it starts at and its opcode, up to the first that is
/// cut short.
fn instructions_of(spirv: &[u32]) -> impl Iterator<Item = (usize, u32, &[u32])> {
    let mut at = SPIRV_HEADER_WORD_COUNT;
    std::iter::from_fn(move || {
        let first = *spirv.get(at)?;
        let instruction = spirv
            .get(at..at + (first >> 16) as usize)
            .filter(|instruction| !instruction.is_empty())?;
        let started_at = at;
        at += instruction.len();
        Some((started_at, first & 0xffff, instruction))
    })
}
