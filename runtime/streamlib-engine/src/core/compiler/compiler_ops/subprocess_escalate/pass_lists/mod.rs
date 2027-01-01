// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frame programs a helper process records its GPU work through: lists of
//! draws, dispatches, copies, mip-chain fills and builds of a scene's meshes, one
//! list one submission.

mod build_of_a_scenes_meshes;
#[cfg(test)]
mod copy_pass_tests;
mod frame_program_channel_of_one_helper;
mod frame_program_declared;
#[cfg(test)]
mod frame_program_declared_tests;
mod frame_program_delta_layout;
#[cfg(test)]
mod frame_program_delta_layout_tests;
mod frame_program_ops;
mod frame_program_resolved;
#[cfg(test)]
mod frame_program_retained_declared_tests;
mod frame_programs_of_one_helper;
mod imported_versions_leased;
#[cfg(test)]
pub(super) mod one_pass_lists_for_tests;
mod passes_without_a_kernel;
mod resources_of_a_list;
#[cfg(test)]
mod resources_of_a_list_tests;
mod selector_choices_of_a_tick;
mod tick_answered_at_its_collection;
mod tick_in_flight;
#[cfg(test)]
pub(super) mod tick_test_hooks;
mod transients_sharing_a_texture;
#[cfg(test)]
mod transients_sharing_a_texture_tests;
mod what_a_copy_holds;
mod what_a_runs_reply_names;
mod what_a_selectors_place_takes;

pub(crate) use frame_program_channel_of_one_helper::FrameProgramChannelOfOneHelper;
#[cfg(test)]
pub(super) use frame_program_declared::{TemporalHistoryFallback, WhenNeverWritten};
pub(super) use frame_program_delta_layout::{PerFrameValueKind, PerFrameValueOfAPass};
pub(super) use frame_program_ops::handle_declare_frame_program;
#[cfg(test)]
pub(super) use frame_program_ops::handle_one_tick;
#[cfg(test)]
pub(super) use frame_program_resolved::PerFrameSlotsOfOnePass;
pub(super) use frame_program_resolved::{
    DispatchValuesForOneTick, DrawCountsForOneTick, DrawValuesForOneTick,
    PerFrameSlotsOfOneDispatch, PerFrameSlotsOfOneDraw, PerFrameUniformBufferOfOneDraw,
    UniformBufferBytesForOneTick, UniformBufferPatchedAt,
    refuse_a_push_constants_slot_on_a_kernel_declaring_none,
};
#[cfg(test)]
pub(super) use frame_program_resolved::{
    FrameProgramResolved, FrameProgramTick, PassValuesForOneTick, resolve_a_frame_program,
};
pub(crate) use frame_programs_of_one_helper::FrameProgramsOfOneHelper;
pub(crate) use frame_programs_of_one_helper::{
    nanoseconds_of, refused_naming_no_program, run_a_frame_program_tick,
};
pub(super) use what_a_selectors_place_takes::WhatASelectorsPlaceTakes;
