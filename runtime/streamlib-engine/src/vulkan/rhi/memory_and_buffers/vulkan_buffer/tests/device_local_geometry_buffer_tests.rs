// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Geometry buffers in DEVICE_LOCAL memory no host mapping reaches, zeroed and
//! filled by GPU commands.

use super::*;

use crate::core::rhi::BufferUsages;

const MEBIBYTE: u64 = 1 << 20;

/// The `byte_count` bytes `buffer` holds from `byte_offset`.
fn bytes_read_back_from(buffer: &HostVulkanBuffer, byte_offset: u64, byte_count: u64) -> Vec<u8> {
    buffer
        .read_back_on_the_gpu(byte_offset, byte_count)
        .expect("read the buffer back on the GPU")
}

/// Memory properties holding one type per entry of `memory_type_flags`, each
/// on heap 0.
fn memory_properties_of(
    memory_type_flags: &[vk::MemoryPropertyFlags],
) -> vk::PhysicalDeviceMemoryProperties {
    let mut memory_properties = vk::PhysicalDeviceMemoryProperties {
        memory_type_count: memory_type_flags.len() as u32,
        memory_heap_count: 1,
        ..Default::default()
    };
    for (memory_type, property_flags) in memory_properties
        .memory_types
        .iter_mut()
        .zip(memory_type_flags)
    {
        memory_type.property_flags = *property_flags;
    }
    memory_properties
}

#[test]
fn a_geometry_buffer_may_be_placed_only_on_device_local_memory_types_the_host_cannot_map() {
    use super::super::device_local_buffer_creation_and_gpu_side_writes::device_local_memory_types_the_host_cannot_map;

    let device_local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
    let host_visible = vk::MemoryPropertyFlags::HOST_VISIBLE;
    let host_coherent = vk::MemoryPropertyFlags::HOST_COHERENT;
    let host_cached = vk::MemoryPropertyFlags::HOST_CACHED;
    let lazily_allocated = vk::MemoryPropertyFlags::LAZILY_ALLOCATED;
    let cases = [
        (
            "a discrete GPU with Resizable BAR off",
            vec![
                vk::MemoryPropertyFlags::empty(),
                device_local,
                host_visible | host_coherent,
                host_visible | host_coherent | host_cached,
                device_local | host_visible | host_coherent,
            ],
            0b00010,
        ),
        (
            "an integrated GPU whose every DEVICE_LOCAL type the host maps",
            vec![
                device_local | host_visible | host_coherent,
                device_local | host_visible | host_coherent | host_cached,
            ],
            0,
        ),
        (
            "MoltenVK on Apple Silicon",
            vec![
                device_local,
                device_local | host_visible | host_coherent,
                device_local | lazily_allocated,
            ],
            0b101,
        ),
    ];
    for (device, memory_type_flags, expected_memory_type_bits) in cases {
        assert_eq!(
            device_local_memory_types_the_host_cannot_map(&memory_properties_of(
                &memory_type_flags
            )),
            expected_memory_type_bits,
            "{device}"
        );
    }
}

/// The size of the largest heap behind a memory type that is both
/// DEVICE_LOCAL and HOST_VISIBLE, or `None` on a device with no such type.
fn largest_host_visible_device_local_heap_byte_size(device: &HostVulkanDevice) -> Option<u64> {
    let memory_properties = device.allocator().get_memory_properties();
    let host_visible_device_local =
        vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE;
    memory_properties.memory_types[..memory_properties.memory_type_count as usize]
        .iter()
        .filter(|memory_type| {
            memory_type
                .property_flags
                .contains(host_visible_device_local)
        })
        .map(|memory_type| memory_properties.memory_heaps[memory_type.heap_index as usize].size)
        .max()
}

#[test]
fn a_geometry_buffer_larger_than_the_host_visible_device_local_heap_lands_device_local_and_fills_on_the_gpu()
 {
    let Ok(device) = HostVulkanDevice::new() else {
        println!(
            "a_geometry_buffer_larger_than_the_host_visible_device_local_heap: no GPU — skipping"
        );
        return;
    };
    // Past a small Resizable-BAR-off window the buffer cannot fit it at all;
    // a device with a large window or none still proves the placement.
    let byte_size = match largest_host_visible_device_local_heap_byte_size(&device) {
        Some(window) if window <= 1024 * MEBIBYTE => window + 4 * MEBIBYTE,
        _ => 64 * MEBIBYTE,
    };
    let buffer = HostVulkanBuffer::new_geometry_for(&device, byte_size, BufferUsages::VERTEX)
        .expect("a geometry buffer larger than the host-visible device-local heap");

    assert_eq!(buffer.size(), byte_size);
    assert!(
        buffer.mapped_ptr().is_null(),
        "a geometry buffer has no host mapping"
    );
    buffer.assert_placed_where_only_the_gpu_reaches(&format!(
        "a geometry buffer of {byte_size} bytes"
    ));
    assert!(
        buffer
            .buffer_usages()
            .contains(BufferUsages::VERTEX | BufferUsages::COPY_DST)
    );

    buffer
        .zero_every_byte_on_the_gpu()
        .expect("zero the buffer on the GPU");
    let last_bytes = [1, 2, 3, 4, 5, 6, 7, 8];
    buffer
        .copy_in_from_host_bytes_on_the_gpu(byte_size - last_bytes.len() as u64, &last_bytes)
        .expect("copy the last bytes in");

    assert_eq!(
        bytes_read_back_from(&buffer, 0, MEBIBYTE),
        vec![0; MEBIBYTE as usize],
        "the first mebibyte is zero"
    );
    assert_eq!(
        bytes_read_back_from(&buffer, byte_size - 16, 16),
        [vec![0; 8], last_bytes.to_vec()].concat(),
        "the copied bytes land at the end and the bytes before them stay zero"
    );
}

#[test]
fn zeroing_a_geometry_buffer_whose_size_is_not_a_multiple_of_four_reaches_its_last_bytes() {
    let Ok(device) = HostVulkanDevice::new() else {
        println!(
            "zeroing_a_geometry_buffer_whose_size_is_not_a_multiple_of_four: no GPU — skipping"
        );
        return;
    };
    let buffer = HostVulkanBuffer::new_geometry_for(&device, 7, BufferUsages::INDEX)
        .expect("a 7-byte geometry buffer");
    buffer
        .copy_in_from_host_bytes_on_the_gpu(0, &[0xff; 7])
        .expect("fill every byte");
    assert_eq!(bytes_read_back_from(&buffer, 0, 7), vec![0xff; 7]);

    buffer
        .zero_every_byte_on_the_gpu()
        .expect("zero the buffer on the GPU");

    assert_eq!(bytes_read_back_from(&buffer, 0, 7), vec![0; 7]);
}

#[test]
fn a_gpu_copy_lands_a_range_of_one_geometry_buffer_inside_another() {
    let Ok(device) = HostVulkanDevice::new() else {
        println!(
            "a_gpu_copy_lands_a_range_of_one_geometry_buffer_inside_another: no GPU — skipping"
        );
        return;
    };
    let source = HostVulkanBuffer::new_geometry_for(&device, 8, BufferUsages::VERTEX)
        .expect("a source geometry buffer");
    source
        .copy_in_from_host_bytes_on_the_gpu(0, &[1, 2, 3, 4, 5, 6, 7, 8])
        .expect("fill the source");
    let destination = HostVulkanBuffer::new_geometry_for(&device, 16, BufferUsages::VERTEX)
        .expect("a destination geometry buffer");
    destination
        .zero_every_byte_on_the_gpu()
        .expect("zero the destination");

    destination
        .copy_in_from_buffer_on_the_gpu(5, &source, 2, 4)
        .expect("copy bytes 2..6 of the source to byte 5");

    assert_eq!(
        bytes_read_back_from(&destination, 0, 16),
        [vec![0; 5], vec![3, 4, 5, 6], vec![0; 7]].concat()
    );
}

#[test]
fn a_gpu_copy_past_a_geometry_buffers_end_and_a_zero_byte_geometry_buffer_are_refused_by_name() {
    let Ok(device) = HostVulkanDevice::new() else {
        println!("a_gpu_copy_past_a_geometry_buffers_end: no GPU — skipping");
        return;
    };
    let buffer = HostVulkanBuffer::new_geometry_for(&device, 16, BufferUsages::VERTEX)
        .expect("a geometry buffer");

    let past_the_end = buffer
        .copy_in_from_host_bytes_on_the_gpu(12, &[0; 8])
        .expect_err("8 bytes from byte 12 overrun 16");
    assert!(
        past_the_end.to_string().contains("exceed"),
        "{past_the_end}"
    );

    let zero_byte_geometry_buffer =
        HostVulkanBuffer::new_geometry_for(&device, 0, BufferUsages::VERTEX);
    assert!(
        matches!(zero_byte_geometry_buffer, Err(Error::Configuration(_))),
        "a zero-byte geometry buffer is refused"
    );
}
