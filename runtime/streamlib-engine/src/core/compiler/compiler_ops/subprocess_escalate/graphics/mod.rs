// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Graphics kernels a helper process registers and draws with.

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod geometry_buffers;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod graphics_batches_of_one_helper;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod linux_and_macos;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod neither_linux_nor_macos;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pipeline_state_from_wire;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use geometry_buffers::{handle_create_geometry_buffer, handle_refill_geometry_buffer};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use graphics_batches_of_one_helper::GraphicsBatchesOfOneHelper;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use linux_and_macos::{handle_register_graphics_kernel, handle_run_graphics_draw_batch};
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) use neither_linux_nor_macos::{
    handle_create_geometry_buffer, handle_refill_geometry_buffer, handle_register_graphics_kernel,
    handle_run_graphics_draw_batch,
};
