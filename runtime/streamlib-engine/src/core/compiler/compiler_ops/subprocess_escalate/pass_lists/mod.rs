// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pass lists a helper process records its GPU work through: draws,
//! dispatches, copies and mip-chain fills, one list one submission.

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod copy_pass_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frame_program_resolved;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod linux_and_macos;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod neither_linux_nor_macos;
#[cfg(test)]
pub(super) mod one_pass_lists_for_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod resources_of_a_list;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod resources_of_a_list_tests;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use frame_program_resolved::{
    DispatchValuesForOneTick, DrawCountsForOneTick, DrawValuesForOneTick,
};
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) use frame_program_resolved::{
    FrameProgramResolved, FrameProgramTick, PassValuesForOneTick, resolve_a_frame_program,
};
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) use linux_and_macos::handle_one_tick;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use linux_and_macos::handle_run_passes;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) use neither_linux_nor_macos::handle_run_passes;
