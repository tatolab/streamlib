// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::rhi::RhiExternalHandle;
use crate::core::rhi::plane_fd_under_test::PlaneFdUnderTest;
use std::os::fd::AsRawFd as _;

/// An OPAQUE_FD-registered surface must import as OPAQUE_FD. This path is
/// reachable the moment a helper process checks out device-export staging,
/// and the failure it prevents is a wrong-type import inside the driver
/// rather than an error the caller could see.
#[test]
fn an_opaque_handle_surface_imports_as_opaque_handle_at_the_stated_memory_type_index() {
    let planes = [PlaneFdUnderTest::mint(), PlaneFdUnderTest::mint()];
    let handles = external_plane_handles_for_flavor(
        "check_out",
        SURFACE_HANDLE_TYPE_OPAQUE_FD,
        planes.iter().map(PlaneFdUnderTest::handed_over).collect(),
        &[64, 128],
        Some(0),
    )
    .unwrap();
    let imported_as: Vec<_> = handles
        .iter()
        .map(|handle| match handle {
            RhiExternalHandle::OpaqueHandle {
                opaque_handle,
                size,
                exporting_allocation_memory_type_index,
            } => (
                opaque_handle.as_raw_fd(),
                *size,
                *exporting_allocation_memory_type_index,
            ),
            RhiExternalHandle::DmaBuf { .. } => panic!("imported as a DMA-BUF: {handle:?}"),
        })
        .collect();
    assert_eq!(
        imported_as,
        [(planes[0].plane_fd, 64, 0), (planes[1].plane_fd, 128, 0)]
    );
}

/// OPAQUE_FD has no fd-properties query, so a surface that never stated
/// the exporter's memory type index has no conforming import; it is
/// refused by name rather than imported at a guessed type.
#[test]
fn an_opaque_handle_surface_without_a_stated_memory_type_index_is_refused_by_name() {
    let plane = PlaneFdUnderTest::mint();
    let refusal = external_plane_handles_for_flavor(
        "lookup",
        SURFACE_HANDLE_TYPE_OPAQUE_FD,
        vec![plane.handed_over()],
        &[64],
        None,
    )
    .unwrap_err();
    let refusal = refusal.to_string();
    assert!(refusal.contains("lookup"), "{refusal}");
    assert!(refusal.contains("vk_memory_type_index"), "{refusal}");
    assert!(plane.was_closed());
}

#[test]
fn a_dma_buf_surface_imports_as_dma_buf() {
    let plane = PlaneFdUnderTest::mint();
    let handles = external_plane_handles_for_flavor(
        "check_out",
        SURFACE_HANDLE_TYPE_DMA_BUF,
        vec![plane.handed_over()],
        &[4096],
        None,
    )
    .unwrap();
    assert!(matches!(
        handles.as_slice(),
        [RhiExternalHandle::DmaBuf { fd, size: 4096 }] if fd.as_raw_fd() == plane.plane_fd
    ));
}

/// A surface registered before the flavor was expressible sends no
/// `handle_type`; the caller substitutes the DMA-BUF default, so every
/// such surface keeps importing exactly as it did.
#[test]
fn the_absent_flavor_default_is_dma_buf() {
    let plane = PlaneFdUnderTest::mint();
    let handles = external_plane_handles_for_flavor(
        "check_out",
        SURFACE_HANDLE_TYPE_DMA_BUF,
        vec![plane.handed_over()],
        &[0],
        None,
    )
    .unwrap();
    assert!(matches!(
        handles.as_slice(),
        [RhiExternalHandle::DmaBuf { fd, .. }] if fd.as_raw_fd() == plane.plane_fd
    ));
}

#[test]
fn an_unknown_flavor_is_refused_by_name() {
    let plane = PlaneFdUnderTest::mint();
    let refusal = external_plane_handles_for_flavor(
        "check_out",
        "io_surface",
        vec![plane.handed_over()],
        &[0],
        None,
    )
    .unwrap_err();
    assert!(
        refusal.to_string().contains("io_surface"),
        "the refusal must name what it got: {refusal}"
    );
}
