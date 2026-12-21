// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which checked-out surfaces have their raw-handle export ordered by the
//! engine, and as what: a pixel buffer as a pixel buffer, by its surface id,
//! and a tensor storage buffer not at all.

use super::pixel_buffer_write_lock_tests::APixelBufferThisHelperAcquires;
use super::tensor_cpu_door_tests::register_the_tensor;
use super::*;
use crate::python_helper_process_pixel_exchange::SurfaceHandedOutAsARawHandle;

const SIDE: u32 = 16;
const TENSOR: &str = "tensor-whose-export-is-not-ordered";

/// A pixel buffer this helper acquired has its raw-handle export ordered as a
/// pixel buffer's, under its surface id; a tensor storage buffer checked out
/// beside it has none ordered.
///
/// Mental-revert: order no export for a pixel buffer, as for a surface whose
/// export the engine does not order, and its raw handle goes out unordered.
#[test]
fn a_pixel_buffers_raw_handle_export_is_ordered_as_a_pixel_buffers() {
    let Some(pixel_buffer) = APixelBufferThisHelperAcquires::checked_in() else {
        return;
    };
    let exchange_client = pixel_buffer.helper();
    let acquired = Python::attach(|python| {
        exchange_client
            .acquire_pixel_buffer(python, SIDE, SIDE, "bgra32")
            .expect("the pixel buffer acquires and imports")
    });
    let pixel_buffer_surface_id = acquired.surface_id.clone();
    let acquired = GpuSurfaceOwnedMemory::new(HelperCheckedOutSurface::PixelBuffer(acquired), None);
    assert_eq!(
        acquired.surface_whose_raw_handle_export_the_engine_orders(),
        Some(SurfaceHandedOutAsARawHandle::PixelBuffer(
            &pixel_buffer_surface_id
        )),
    );

    let _registered_tensor =
        register_the_tensor(&pixel_buffer.share, &pixel_buffer.host_device, TENSOR);
    let tensor = exchange_client
        .check_out_and_import(TENSOR)
        .expect("the tensor storage buffer checks out");
    assert!(
        matches!(tensor, HelperCheckedOutSurface::StorageBuffer(_)),
        "a storage_buffer registration must check out as a storage buffer"
    );
    let tensor = GpuSurfaceOwnedMemory::new(tensor, None);
    assert_eq!(
        tensor.surface_whose_raw_handle_export_the_engine_orders(),
        None
    );
}
