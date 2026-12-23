// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frame programs a helper process records its GPU work through: lists of
//! draws, dispatches, copies and mip-chain fills, one list one submission.

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod copy_made_of_a_version;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod copy_pass_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frame_program_channel_of_one_helper;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frame_program_declared;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod frame_program_declared_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frame_program_delta_layout;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod frame_program_delta_layout_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frame_program_resolved;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod frame_program_retained_declared_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frame_programs_of_one_helper;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod imported_versions_leased;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod linux_and_macos;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod neither_linux_nor_macos;
#[cfg(test)]
pub(super) mod one_pass_lists_for_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod passes_without_a_kernel;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod resources_of_a_list;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod resources_of_a_list_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod selector_choices_of_a_tick;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod tick_answered_at_its_collection;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod tick_in_flight;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) mod tick_test_hooks;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod transients_sharing_a_texture;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod transients_sharing_a_texture_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod what_a_runs_reply_names;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod what_a_selectors_place_takes;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use frame_program_channel_of_one_helper::FrameProgramChannelOfOneHelper;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) use frame_program_declared::{TemporalHistoryFallback, WhenNeverWritten};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use frame_program_delta_layout::{PerFrameValueKind, PerFrameValueOfAPass};
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) use frame_program_resolved::PerFrameSlotsOfOnePass;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use frame_program_resolved::{
    DispatchValuesForOneTick, DrawCountsForOneTick, DrawValuesForOneTick,
    PerFrameSlotsOfOneDispatch, PerFrameSlotsOfOneDraw, PerFrameUniformBufferOfOneDraw,
    UniformBufferBytesForOneTick, UniformBufferPatchedAt,
    refuse_a_push_constants_slot_on_a_kernel_declaring_none,
};
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) use frame_program_resolved::{
    FrameProgramResolved, FrameProgramTick, PassValuesForOneTick, resolve_a_frame_program,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use frame_programs_of_one_helper::FrameProgramsOfOneHelper;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use frame_programs_of_one_helper::{
    nanoseconds_of, refused_naming_no_program, run_a_frame_program_tick,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use linux_and_macos::handle_declare_frame_program;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) use linux_and_macos::handle_one_tick;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) use neither_linux_nor_macos::handle_declare_frame_program;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use what_a_selectors_place_takes::WhatASelectorsPlaceTakes;
