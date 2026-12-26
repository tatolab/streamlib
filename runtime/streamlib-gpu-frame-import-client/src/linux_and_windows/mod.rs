// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Linux and Windows arm: the surface-sharing connection, and a pool slot's
//! memory, a pixel buffer's or a texture's, as one opaque handle or, on Linux, as
//! DMA-BUF planes.

mod gpu_pool_slot_of_a_viewer;
mod surface_share_connection_of_this_importer;

#[cfg(target_os = "linux")]
pub use gpu_pool_slot_of_a_viewer::DmaBufPlaneOfAGpuPoolSlotOfAViewer;
pub use gpu_pool_slot_of_a_viewer::GpuPoolSlotOfAViewer;
pub use surface_share_connection_of_this_importer::{
    SurfaceShareConnectionOfThisImporter, SurfaceShareTransferredHandle,
};
