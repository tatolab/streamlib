// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The handles a kernel's bindings hold on to, those in an array of resources
//! included.

use pyo3::types::{PyDict, PyList};

use super::pixel_buffer_write_lock_tests::APixelBufferThisHelperAcquires;
use super::*;
use crate::python_node_context::kernels::bound_surface_handles;

const SIDE: u32 = 16;

/// A handle bound by itself, one given in a list and one given by its element
/// of an array are each held, and an id beside them is not one.
///
/// Mental-revert: look at each binding's own value alone, and a pass list lets
/// go of a texture its caller bound in an array and dropped.
#[test]
fn a_handle_bound_in_an_array_is_held_like_one_bound_by_itself() {
    let Some(pixel_buffer) = APixelBufferThisHelperAcquires::checked_in() else {
        return;
    };
    let exchange_client = pixel_buffer.helper();
    Python::attach(|python| {
        let acquired = exchange_client
            .acquire_pixel_buffer(python, SIDE, SIDE, "bgra32")
            .expect("the pixel buffer is acquired");
        let handle = Bound::new(
            python,
            PythonGpuSurfaceHandle::from_helper_checked_out_surface(
                HelperCheckedOutSurface::PixelBuffer(acquired),
            ),
        )
        .expect("the handle binds");
        let by_element = PyDict::new(python);
        by_element.set_item(0, "an id").unwrap();
        by_element.set_item(3, &handle).unwrap();
        let bindings = PyDict::new(python);
        bindings.set_item("alone", &handle).unwrap();
        bindings
            .set_item("listed", PyList::new(python, [&handle, &handle]).unwrap())
            .unwrap();
        bindings.set_item("by_element", by_element).unwrap();
        bindings.set_item("by_id", "an id").unwrap();

        let held = bound_surface_handles(&bindings).expect("the bindings read");

        assert_eq!(held.len(), 4);
        assert!(held.iter().all(|held| held.is(&handle)));
    });
}
