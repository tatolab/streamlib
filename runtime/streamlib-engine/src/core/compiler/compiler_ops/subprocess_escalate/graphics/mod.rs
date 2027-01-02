// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Graphics kernels a helper process registers and draws with.

mod bytes_read_from_mapped_memory;
mod geometry_buffers;
mod graphics_kernel_ops;
mod helper_buffers_rewritten_once_unread;
mod meshes_of_one_draw;
mod one_graphics_draw;
mod pass_lists_of_one_helper;
mod pipeline_state_from_wire;
mod rates_of_one_draw;
mod target_of_one_draw;
#[cfg(test)]
mod tests;
mod textures_the_draws_sample;
mod uniform_buffer_patched_at;
mod uniform_buffers_of_one_draw;
mod viewport_and_scissor_checked;

pub(super) use geometry_buffers::{
    geometry_buffer_the_helper_holds, handle_create_geometry_buffer, handle_refill_geometry_buffer,
};
pub(super) use graphics_kernel_ops::handle_register_graphics_kernel;
pub(super) use helper_buffers_rewritten_once_unread::{
    handle_order_a_storage_buffer_rewrite, handle_wait_for_the_gpu_reads_of_a_pixel_buffer,
    wait_for_the_gpu_reads_of_a_pixel_buffer,
};
pub(super) use meshes_of_one_draw::handle_name_the_meshes_of_a_vertex_buffer;
pub(super) use one_graphics_draw::{
    GraphicsDrawResolvedOnce, declare_one_graphics_draw_for_a_tick, every_subresource_of,
    resolve_one_graphics_draw,
};
pub(super) use pass_lists_of_one_helper::{
    GpuTimesKeptFor, PassListAdmission, PassListNumbered, PassListsOfOneHelper,
};
pub(super) use textures_the_draws_sample::TexturesSampledByPlace;
pub(super) use viewport_and_scissor_checked::why_a_viewport_and_scissor_are_refused;
