// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A shader rewritten to count in a storage buffer of its own descriptor set, as a recording that
//! counts asks. The rewriting is of the module's words, so whatever else the module holds is kept as
//! it is.

use rspirv_reflect::spirv::{Decoration, MemoryModel, Op, Scope, StorageClass};

use super::kernel_binding_names::SPIRV_HEADER_WORD_COUNT;

/// The descriptor set of the numbers a shader counts in; a kernel's own bindings are all in set 0.
pub(crate) const DESCRIPTOR_SET_OF_THE_COUNTS: u32 = 1;
/// The storage buffer in that set, one 32-bit number after another.
pub(crate) const BINDING_OF_THE_COUNTS: u32 = 0;

const VERSION_WORD: usize = 1;
const ID_BOUND_WORD: usize = 3;
/// The first version whose storage buffers have a storage class of their own.
const SPIRV_1_3: u32 = 0x0001_0300;
/// The first version whose entry points name every variable they use.
const SPIRV_1_4: u32 = 0x0001_0400;
const BYTES_OF_A_NUMBER: u32 = size_of::<u32>() as u32;

/// A module that can be made to count, and the places in it the numbers are declared at.
pub(super) struct ModuleToCountIn<'words> {
    spirv: &'words [u32],
    version: u32,
    id_bound: u32,
    /// Its own 32-bit unsigned type, which a module declares once at most.
    pub(super) unsigned_word: Option<u32>,
    scope_of_the_counts: Scope,
    last_decoration_at: usize,
    first_function_at: usize,
}

impl<'words> ModuleToCountIn<'words> {
    /// `None` for a module that keeps something in the numbers' descriptor set, or that is not
    /// SPIR-V 1.3 or later.
    pub(super) fn read_from(spirv: &'words [u32]) -> Option<Self> {
        let version = *spirv.get(VERSION_WORD).filter(|&&it| it >= SPIRV_1_3)?;
        let mut unsigned_word = None;
        let mut scope_of_the_counts = Scope::Device;
        let mut last_decoration_at = None;
        let mut first_function_at = None;
        for (at, op, instruction) in instructions_of(spirv) {
            match (op, &instruction[1..]) {
                (op, [_, model]) if op == Op::MemoryModel as u32 => {
                    // The Vulkan memory model takes device scope only with a feature of its own.
                    if *model == MemoryModel::Vulkan as u32 {
                        scope_of_the_counts = Scope::QueueFamily;
                    }
                }
                (op, [id, 32, 0]) if op == Op::TypeInt as u32 => unsigned_word = Some(*id),
                (op, operands) if op == Op::Decorate as u32 => {
                    if let [_, decoration, DESCRIPTOR_SET_OF_THE_COUNTS] = operands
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
                _ => {}
            }
        }
        Some(Self {
            spirv,
            version,
            id_bound: *spirv.get(ID_BOUND_WORD)?,
            unsigned_word,
            scope_of_the_counts,
            last_decoration_at: last_decoration_at?,
            first_function_at: first_function_at?,
        })
    }

    /// The module with `numbers` numbers to count in. `rewrite` is handed each instruction, by its
    /// opcode and its words, before it is written, and may write what counts ahead of it; it answers
    /// whether the instruction stays.
    pub(super) fn counting_in(
        self,
        numbers: u32,
        mut rewrite: impl FnMut(u32, &[u32], &mut WordsOfACountingModule) -> bool,
    ) -> Vec<u32> {
        let mut next_id = self.id_bound;
        let mut fresh_id = || {
            next_id += 1;
            next_id - 1
        };
        let counts = TheCounts {
            unsigned_word: self.unsigned_word.unwrap_or_else(&mut fresh_id),
            block: fresh_id(),
            pointer_to_the_block: fresh_id(),
            variable: fresh_id(),
            pointer_to_a_number: fresh_id(),
            zero: fresh_id(),
            one: fresh_id(),
            scope: fresh_id(),
            sum_and_carry: fresh_id(),
            places: (0..numbers).map(|_| fresh_id()).collect(),
        };
        let mut counting = WordsOfACountingModule {
            words: self.spirv[..SPIRV_HEADER_WORD_COUNT].to_vec(),
            counts,
            next_id,
        };
        for (at, op, instruction) in instructions_of(self.spirv) {
            if at == self.first_function_at {
                counting.declare(self.unsigned_word.is_none(), self.scope_of_the_counts);
            }
            if rewrite(op, instruction, &mut counting) {
                let added_from = counting.words.len();
                counting.words.extend_from_slice(instruction);
                if op == Op::EntryPoint as u32 && self.version >= SPIRV_1_4 {
                    counting.words.push(counting.counts.variable);
                    counting.words[added_from] += 1 << 16;
                }
            }
            if at == self.last_decoration_at {
                counting.decorate();
            }
        }
        counting.words[ID_BOUND_WORD] = counting.next_id;
        counting.words
    }
}

/// A module being written, with the numbers it counts in.
pub(super) struct WordsOfACountingModule {
    words: Vec<u32>,
    counts: TheCounts,
    next_id: u32,
}

/// The ids of what the numbers are made of.
struct TheCounts {
    unsigned_word: u32,
    block: u32,
    pointer_to_the_block: u32,
    variable: u32,
    pointer_to_a_number: u32,
    zero: u32,
    one: u32,
    scope: u32,
    /// The type of two unsigned words a sum and what it carries are answered as.
    sum_and_carry: u32,
    /// The constant of each number's place in the block.
    places: Vec<u32>,
}

impl WordsOfACountingModule {
    /// Add one to the number at `place`.
    pub(super) fn add_one_to(&mut self, place: u32) {
        let one = self.counts.one;
        self.change(Op::AtomicIAdd, place, one);
    }

    /// Add `value`, a 32-bit unsigned number the shader holds, to the 64-bit number whose lower half
    /// is at `place` and whose upper one is after it.
    pub(super) fn add_to_the_long_number_at(&mut self, place: u32, value: u32) {
        let before = self.change(Op::AtomicIAdd, place, value);
        let [sum_and_carry, carry] = self.fresh_ids();
        let (of_both, unsigned_word) = (self.counts.sum_and_carry, self.counts.unsigned_word);
        self.push(Op::IAddCarry, &[of_both, sum_and_carry, before, value]);
        self.push(
            Op::CompositeExtract,
            &[unsigned_word, carry, sum_and_carry, 1],
        );
        self.change(Op::AtomicIAdd, place + 1, carry);
    }

    /// Keep the larger of the number at `place` and `value`.
    pub(super) fn keep_the_most(&mut self, place: u32, value: u32) {
        self.change(Op::AtomicUMax, place, value);
    }

    pub(super) fn push(&mut self, op: Op, operands: &[u32]) {
        push(&mut self.words, op, operands);
    }

    fn fresh_ids(&mut self) -> [u32; 2] {
        self.next_id += 2;
        [self.next_id - 2, self.next_id - 1]
    }

    /// The id of what the number at `place` was before the change.
    fn change(&mut self, change: Op, place: u32, value: u32) -> u32 {
        let [number, before] = self.fresh_ids();
        let counts = &self.counts;
        push(
            &mut self.words,
            Op::AccessChain,
            &[
                counts.pointer_to_a_number,
                number,
                counts.variable,
                counts.places[place as usize],
            ],
        );
        push(
            &mut self.words,
            change,
            // Its memory semantics are none, which is zero: it orders nothing else.
            &[
                counts.unsigned_word,
                before,
                number,
                counts.scope,
                counts.zero,
                value,
            ],
        );
        before
    }

    fn decorate(&mut self) {
        let TheCounts {
            block, variable, ..
        } = self.counts;
        let decorations: [&[u32]; 3] = [
            &[block, Decoration::Block as u32],
            &[
                variable,
                Decoration::DescriptorSet as u32,
                DESCRIPTOR_SET_OF_THE_COUNTS,
            ],
            &[variable, Decoration::Binding as u32, BINDING_OF_THE_COUNTS],
        ];
        for decoration in decorations {
            push(&mut self.words, Op::Decorate, decoration);
        }
        for place in 0..self.counts.places.len() as u32 {
            push(
                &mut self.words,
                Op::MemberDecorate,
                &[
                    block,
                    place,
                    Decoration::Offset as u32,
                    place * BYTES_OF_A_NUMBER,
                ],
            );
        }
    }

    fn declare(&mut self, declares_the_unsigned_word: bool, scope: Scope) {
        let (words, counts) = (&mut self.words, &self.counts);
        let unsigned_word = counts.unsigned_word;
        if declares_the_unsigned_word {
            push(words, Op::TypeInt, &[unsigned_word, 32, 0]);
        }
        let in_a_storage_buffer = StorageClass::StorageBuffer as u32;
        let mut block = vec![unsigned_word; counts.places.len() + 1];
        block[0] = counts.block;
        push(words, Op::TypeStruct, &block);
        push(
            words,
            Op::TypeStruct,
            &[counts.sum_and_carry, unsigned_word, unsigned_word],
        );
        for (pointer, to) in [
            (counts.pointer_to_the_block, counts.block),
            (counts.pointer_to_a_number, unsigned_word),
        ] {
            push(words, Op::TypePointer, &[pointer, in_a_storage_buffer, to]);
        }
        push(
            words,
            Op::Variable,
            &[
                counts.pointer_to_the_block,
                counts.variable,
                in_a_storage_buffer,
            ],
        );
        let places = counts.places.iter().copied().zip(0..);
        for (constant, value) in [
            (counts.zero, 0),
            (counts.one, 1),
            (counts.scope, scope as u32),
        ]
        .into_iter()
        .chain(places)
        {
            push(words, Op::Constant, &[unsigned_word, constant, value]);
        }
    }
}

fn push(words: &mut Vec<u32>, op: Op, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | op as u32);
    words.extend_from_slice(operands);
}

/// Each instruction of `spirv` with the word it starts at and its opcode, up to the first that is
/// cut short.
pub(super) fn instructions_of(spirv: &[u32]) -> impl Iterator<Item = (usize, u32, &[u32])> {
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
