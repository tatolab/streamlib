// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The numbers a shader tells, by printing `tells <its name>: %u` and a 32-bit unsigned number: left
//! out of what runs, and added up by what a recording that asks for them runs in its place.

use std::sync::Arc;

use rspirv_reflect::spirv::{ExecutionMode, Op};

use super::spirv_counting_in_a_storage_buffer::{ModuleToCountIn, instructions_of};

/// The most numbers one shader tells: it tells no more by their names.
pub(crate) const MOST_NUMBERS_A_SHADER_TELLS: u32 = 8;
/// What is counted of each number, in this order: how many times it was told, all it was told added
/// up, in two halves with the lower first, and the most.
pub(crate) const COUNTED_OF_A_NUMBER_TOLD: u32 = 4;

/// The instruction set a shader's `printf` is of, and its one instruction.
const PRINTING: &str = "NonSemantic.DebugPrintf";
const PRINTS: u32 = 1;
const TELLS: &str = "tells ";
const A_NUMBER: &str = ": %u";

/// `spirv` with nothing it prints, which no recording reads and which a driver may not take. `None`
/// for a shader that prints nothing.
pub(crate) fn spirv_without_what_it_prints(spirv: &[u32]) -> Option<Vec<u32>> {
    let printing = what_prints_in(spirv)?;
    let first_instruction = instructions_of(spirv).next()?.0;
    let mut printing_nothing = spirv[..first_instruction].to_vec();
    for (_, op, instruction) in instructions_of(spirv) {
        if !is_of_what_prints(printing, op, instruction) {
            printing_nothing.extend_from_slice(instruction);
        }
    }
    Some(printing_nothing)
}

/// A shader adding up the numbers it tells, and their names, each at its place.
pub(crate) struct SpirvAddingUpWhatItTells {
    pub(crate) spirv: Vec<u32>,
    pub(crate) names: Arc<[Arc<str>]>,
}

/// `spirv`, a shader of pixels, adding up each number it tells. `None` for one that tells none, and
/// for one that can't be made to count.
///
/// One that writes memory is run for the pixels behind others too, which it is kept from where it
/// may be: where it leaves no pixel out, or `writes_depth` is false.
pub(crate) fn spirv_adding_up_what_it_tells(
    spirv: &[u32],
    writes_depth: bool,
) -> Option<SpirvAddingUpWhatItTells> {
    let printing = what_prints_in(spirv)?;
    let module = ModuleToCountIn::read_from(spirv)?;
    let unsigned_word = module.unsigned_word?;
    let told = numbers_told_in(spirv, printing, unsigned_word);
    if told.names.is_empty() {
        return None;
    }
    let tests_depth_first = may_test_depth_first(spirv, writes_depth);
    let counted = told.names.len() as u32 * COUNTED_OF_A_NUMBER_TOLD;
    let mut next_told = told.each_time.into_iter().peekable();
    let mut at = 0;
    let spirv = module.counting_in(counted, |op, instruction, module| {
        at += 1;
        if let Some(Told { number, value, .. }) = next_told.next_if(|told| told.instruction == at) {
            let first = number * COUNTED_OF_A_NUMBER_TOLD;
            module.add_one_to(first);
            module.add_to_the_long_number_at(first + 1, value);
            module.keep_the_most(first + 3, value);
        }
        if op == Op::ExecutionMode as u32 && tests_depth_first == Some(at) {
            let entry_point = instruction[1];
            module.push(
                Op::ExecutionMode,
                &[entry_point, ExecutionMode::EarlyFragmentTests as u32],
            );
        }
        !is_of_what_prints(printing, op, instruction)
    });
    Some(SpirvAddingUpWhatItTells {
        spirv,
        names: told.names.into(),
    })
}

/// Each time a shader tells a number, in order, and the numbers' names.
struct NumbersTold {
    names: Vec<Arc<str>>,
    each_time: Vec<Told>,
}

struct Told {
    /// Its instruction's place in the module, counted from 1.
    instruction: usize,
    /// The number's place among the names.
    number: u32,
    /// The id of what is told.
    value: u32,
}

fn numbers_told_in(spirv: &[u32], printing: u32, unsigned_word: u32) -> NumbersTold {
    let mut told = NumbersTold {
        names: Vec::new(),
        each_time: Vec::new(),
    };
    let mut strings = std::collections::HashMap::new();
    let mut unsigned_numbers = std::collections::HashSet::new();
    for (instruction, (_, op, words)) in (1..).zip(instructions_of(spirv)) {
        match &words[1..] {
            [id, text @ ..] if op == Op::String as u32 => {
                strings.insert(*id, text_of(text));
            }
            [_, _, _, PRINTS, printed, value] if is_of_what_prints(printing, op, words) => {
                let Some(name) = strings.get(printed).and_then(|printed| name_told(printed)) else {
                    continue;
                };
                if !unsigned_numbers.contains(value) {
                    tracing::warn!(
                        name,
                        "a shader tells a number that is no `uint`, and none is counted"
                    );
                    continue;
                }
                let known = told.names.iter().position(|known| **known == *name);
                let number = known.unwrap_or_else(|| {
                    told.names.push(name.into());
                    told.names.len() - 1
                }) as u32;
                if number >= MOST_NUMBERS_A_SHADER_TELLS {
                    tracing::warn!(name, "a shader tells more numbers than are counted");
                    continue;
                }
                told.each_time.push(Told {
                    instruction,
                    number,
                    value: *value,
                });
            }
            // What answers a number names its type first and itself after it.
            [answers, id, ..] if *answers == unsigned_word => {
                unsigned_numbers.insert(*id);
            }
            _ => {}
        }
    }
    told.names.truncate(MOST_NUMBERS_A_SHADER_TELLS as usize);
    told
}

/// The name in `tells <name>: %u`.
fn name_told(printed: &str) -> Option<&str> {
    let name = printed.strip_prefix(TELLS)?.strip_suffix(A_NUMBER)?;
    (!name.is_empty()).then_some(name)
}

/// The id of the instruction set `spirv` prints by.
fn what_prints_in(spirv: &[u32]) -> Option<u32> {
    instructions_of(spirv).find_map(|(_, op, words)| match &words[1..] {
        [id, name @ ..] if op == Op::ExtInstImport as u32 && text_of(name) == PRINTING => Some(*id),
        _ => None,
    })
}

/// Whether an instruction prints, or brings in `printing`, what prints.
fn is_of_what_prints(printing: u32, op: u32, instruction: &[u32]) -> bool {
    match &instruction[1..] {
        [id, ..] if op == Op::ExtInstImport as u32 => *id == printing,
        [_, _, set, ..] if op == Op::ExtInst as u32 => *set == printing,
        _ => false,
    }
}

/// The place, counted from 1, of an execution mode of a shader whose pixels may be tested against
/// the depths before it runs, where nothing else says so. `None` for one that says what its depth is
/// or that it is tested first already, and for one leaving pixels out while `writes_depth`, which
/// would then have written theirs.
fn may_test_depth_first(spirv: &[u32], writes_depth: bool) -> Option<usize> {
    let mut an_execution_mode = None;
    for (at, (_, op, words)) in (1..).zip(instructions_of(spirv)) {
        let leaves_pixels_out = [
            Op::Kill,
            Op::TerminateInvocation,
            Op::DemoteToHelperInvocation,
        ]
        .iter()
        .any(|leaves| *leaves as u32 == op);
        if leaves_pixels_out && writes_depth {
            return None;
        }
        if let [_, mode, ..] = &words[1..]
            && op == Op::ExecutionMode as u32
        {
            if [
                ExecutionMode::EarlyFragmentTests as u32,
                ExecutionMode::DepthReplacing as u32,
            ]
            .contains(mode)
            {
                return None;
            }
            an_execution_mode = Some(at);
        }
    }
    an_execution_mode
}

/// The text `words` hold, four bytes in each, up to its end.
fn text_of(words: &[u32]) -> String {
    let bytes: Vec<u8> = words
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .take_while(|byte| *byte != 0)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests;
