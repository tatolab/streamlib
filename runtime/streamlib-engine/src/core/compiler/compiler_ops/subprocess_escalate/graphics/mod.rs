// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Graphics kernels a helper process registers and draws with.

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod geometry_buffers;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod helper_buffers_rewritten_once_unread;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod linux_and_macos;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod neither_linux_nor_macos;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod one_graphics_draw;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pass_lists_of_one_helper;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pipeline_state_from_wire;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod target_of_one_draw;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod uniform_buffer_patched_at;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod viewport_and_scissor_checked;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use geometry_buffers::{handle_create_geometry_buffer, handle_refill_geometry_buffer};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use helper_buffers_rewritten_once_unread::{
    handle_order_a_storage_buffer_rewrite, handle_wait_for_the_gpu_reads_of_a_pixel_buffer,
    wait_for_the_gpu_reads_of_a_pixel_buffer,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use linux_and_macos::handle_register_graphics_kernel;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) use neither_linux_nor_macos::{
    handle_create_geometry_buffer, handle_order_a_storage_buffer_rewrite,
    handle_refill_geometry_buffer, handle_register_graphics_kernel,
    handle_wait_for_the_gpu_reads_of_a_pixel_buffer,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use one_graphics_draw::{
    GraphicsDrawResolvedOnce, declare_one_graphics_draw_for_a_tick, every_subresource_of,
    resolve_one_graphics_draw, what_a_binding_of_the_kind_takes,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use pass_lists_of_one_helper::{
    GpuTimesKeptFor, PassListAdmission, PassListsOfOneHelper,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use viewport_and_scissor_checked::why_a_viewport_and_scissor_are_refused;
