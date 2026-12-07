// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tensor storage buffer a helper names by surface id read on the CPU: its bytes copied into a
//! host-visible staging with no pixel shape, and never written back.

use super::*;
use crate::core::rhi::{TensorElementType, TensorStorageBufferLayout};

/// Face landmarks' points: 478 of them, three float32 numbers each.
fn face_points_layout() -> TensorStorageBufferLayout {
    TensorStorageBufferLayout::new(vec![478, 3], TensorElementType::Float32)
        .expect("a 478x3 float32 layout")
}

/// A tensor registered under a fresh surface id the way a helper's acquisition registers it,
/// answering the id a frame of it is published under.
fn a_registered_tensor(gpu: &GpuContext, buffer: &crate::core::rhi::Buffer) -> String {
    let slot_id = uuid::Uuid::new_v4().to_string();
    gpu.register_buffer_in_the_parent_wide_map(&slot_id, buffer.clone());
    format!("{slot_id}#1")
}

/// The payoff: a CPU reader gets the tensor's bytes, in order, off the staging's mapping.
///
/// Mental-revert: without the storage buffer backing, the staging open falls through to the
/// pixel buffer lookup and refuses the id as neither a pixel buffer nor a texture.
/// GPU-gated: skips when no device is present.
#[test]
fn a_cpu_readback_of_a_tensor_storage_buffer_lands_its_bytes_on_the_mapping() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let layout = face_points_layout();
    let tensor = gpu
        .acquire_storage_buffer(&layout)
        .expect("acquire a host-visible tensor to stamp");
    let numbers: Vec<u8> = (0..layout.byte_size())
        .map(|index| (index % 251) as u8)
        .collect();
    tensor
        .write_from(&numbers)
        .expect("stamp the tensor's numbers");
    let surface_id = a_registered_tensor(&gpu, &tensor);

    let staging = gpu
        .surface_export_staging(&surface_id, SurfaceExportStagingResidency::HostVisible)
        .expect("a tensor's cpu-readback staging");
    gpu.refill_surface_export_staging(&staging, &surface_id)
        .expect("refill the staging from the tensor");

    let mapped = staging
        .staging_buffer()
        .expect("a buffer staging")
        .mapped_ptr();
    assert!(!mapped.is_null(), "a cpu-readback staging is mapped");
    // SAFETY: the mapping spans the whole staging, which outlives this read,
    // and the refill above finished on the host before it returned.
    let read = unsafe { std::slice::from_raw_parts(mapped, staging.staging_byte_size() as usize) };
    assert_eq!(staging.staging_byte_size(), layout.byte_size());
    assert_eq!(
        read,
        numbers.as_slice(),
        "the staging holds the tensor's bytes in order"
    );
    assert_eq!(
        staging.pixel_format(),
        None,
        "a tensor's bytes carry no pixel shape"
    );
}

/// The tensor a helper's node output pool hands on is device-local memory no mapping reaches;
/// its staging opens and refills all the same.
/// GPU-gated: skips when no device is present.
#[test]
fn a_device_local_tensor_crossing_to_a_helper_is_read_through_its_staging() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let layout = face_points_layout();
    let tensor = gpu
        .acquire_storage_buffer_of_flavour(
            &layout,
            crate::core::context::StorageBufferAllocationFlavour::CrossesToAHelperProcess,
        )
        .expect("acquire a tensor that crosses to a helper");
    // Stamped on the device, as a producer's write lands: copied in from a
    // host-visible tensor holding the numbers.
    let numbers: Vec<u8> = (0..layout.byte_size())
        .map(|index| (index % 241) as u8)
        .collect();
    let stamp = gpu
        .acquire_storage_buffer(&layout)
        .expect("acquire a host-visible tensor to stamp from");
    stamp.write_from(&numbers).expect("stamp the numbers");
    let mut recorder = gpu
        .create_command_recorder("device_local_tensor_stamp")
        .expect("a stamp recorder");
    recorder.begin().expect("begin the stamp");
    recorder
        .record_copy_buffer_to_buffer(&stamp, &tensor, layout.byte_size())
        .expect("copy the numbers onto the device-local tensor");
    recorder.submit_and_wait().expect("submit the stamp");
    let surface_id = a_registered_tensor(&gpu, &tensor);

    let staging = gpu
        .surface_export_staging(&surface_id, SurfaceExportStagingResidency::HostVisible)
        .expect("a device-local tensor's cpu-readback staging");
    gpu.refill_surface_export_staging(&staging, &surface_id)
        .expect("refill the staging from the device-local tensor");

    let mapped = staging
        .staging_buffer()
        .expect("a buffer staging")
        .mapped_ptr();
    // SAFETY: the mapping spans the whole staging, which outlives this read,
    // and the refill above finished on the host before it returned.
    let read = unsafe { std::slice::from_raw_parts(mapped, staging.staging_byte_size() as usize) };
    assert_eq!(
        read,
        numbers.as_slice(),
        "the staging holds the device-local tensor's bytes in order"
    );
}

/// A reader's copy of a tensor is never published back over the tensor, nor shown to a display.
/// GPU-gated: skips when no device is present.
#[test]
fn a_tensors_staging_is_read_only_and_never_a_displays() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let layout = face_points_layout();
    let tensor = gpu
        .acquire_storage_buffer(&layout)
        .expect("acquire a tensor");
    let surface_id = a_registered_tensor(&gpu, &tensor);
    let staging = gpu
        .surface_export_staging(&surface_id, SurfaceExportStagingResidency::HostVisible)
        .expect("a tensor's cpu-readback staging");
    gpu.refill_surface_export_staging(&staging, &surface_id)
        .expect("refill the staging from the tensor");

    assert!(!staging.writable());
    let write_back = gpu
        .copy_surface_export_staging_back_to_surface(&staging, &surface_id)
        .expect_err("a tensor's staging is never written back");
    assert!(
        write_back.to_string().contains("tensor storage buffer"),
        "the refusal names the tensor: {write_back}"
    );
    let Err(display) = gpu.surface_export_staging(
        &surface_id,
        SurfaceExportStagingResidency::DisplayImportable,
    ) else {
        panic!("a tensor has no image for a display");
    };
    assert!(
        display.to_string().contains("tensor storage buffer"),
        "the refusal names the tensor: {display}"
    );
}

/// A tensor whose buffer goes away takes its staging with it: a staging nothing can refill would
/// hold its memory and its surface-share entry until the GPU context is destroyed.
///
/// Mental-revert: without the eviction on unregister, the staging stays cached and the second
/// open hands the same one back.
/// GPU-gated: skips when no device is present.
#[test]
fn a_tensor_unregistered_from_the_parent_takes_its_staging_with_it() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let layout = face_points_layout();
    let tensor = gpu
        .acquire_storage_buffer(&layout)
        .expect("acquire a tensor to stage");
    let surface_id = a_registered_tensor(&gpu, &tensor);
    let open = |gpu: &GpuContext| {
        gpu.surface_export_staging(&surface_id, SurfaceExportStagingResidency::HostVisible)
            .expect("a tensor's cpu-readback staging")
    };
    let first = open(&gpu);
    assert!(
        Arc::ptr_eq(&first, &open(&gpu)),
        "kept while the tensor is registered"
    );

    gpu.unregister_buffer_from_the_parent_wide_map(&surface_id);
    gpu.register_buffer_in_the_parent_wide_map(&surface_id, tensor.clone());

    assert!(
        !Arc::ptr_eq(&first, &open(&gpu)),
        "the staging went with the unregistered tensor"
    );
}
