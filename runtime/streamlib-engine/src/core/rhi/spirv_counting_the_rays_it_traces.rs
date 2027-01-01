// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A shader that traces rays inline, rewritten to count them: each ray query it starts first adds
//! one to a number.

use rspirv_reflect::spirv::Op;

use super::spirv_counting_in_a_storage_buffer::{ModuleToCountIn, instructions_of};

/// `spirv` counting every ray query it starts, in the first number. `None` for a module that starts
/// none, and for one that can't be made to count.
pub(crate) fn spirv_counting_the_rays_it_traces(spirv: &[u32]) -> Option<Vec<u32>> {
    let starts_a_ray = Op::RayQueryInitializeKHR as u32;
    instructions_of(spirv).find(|(_, op, _)| *op == starts_a_ray)?;
    let counting = ModuleToCountIn::read_from(spirv)?.counting_in(1, |op, _, module| {
        if op == starts_a_ray {
            module.add_one_to(0);
        }
        true
    });
    Some(counting)
}
