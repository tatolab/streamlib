// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use vulkanalia::vk::Handle as _;

use super::*;
use crate::core::rhi::{BufferUsages, TextureDescriptor, TextureFormat, TextureUsages};
use crate::vulkan::rhi::{HostVulkanBuffer, HostVulkanDevice, HostVulkanTexture};

/// Every byte the allocator has given out of the card's own memory.
fn bytes_given_out_on_the_card(allocator: &AllocatorNotingWhatItHolds) -> u64 {
    let memory = allocator.get_memory_properties();
    let statistics = allocator.calculate_statistics().expect("its statistics");
    memory
        .memory_heaps
        .iter()
        .zip(statistics.memoryHeap)
        .filter(|(heap, _)| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
        .map(|(_, heap)| heap.statistics.allocationBytes)
        .sum()
}

fn in_all(by_use: CardMemoryByUse) -> u64 {
    let CardMemoryByUse {
        pictures,
        meshes,
        ray_tracing_structures,
        other_buffers,
    } = by_use;
    pictures + meshes + ray_tracing_structures + other_buffers
}

/// Fail-without-fix: an image or a buffer made past the note, or still noted once destroyed, and the
/// kinds no longer add up to what the allocator gave out.
#[test]
fn what_the_cards_memory_is_for_adds_up_to_all_the_allocator_gave_out() {
    let Ok(device) = HostVulkanDevice::new() else {
        println!("Skipping test — no Vulkan device available");
        return;
    };
    let allocator = device.allocator();
    let before = allocator.card_memory_by_use();
    assert_eq!(in_all(before), bytes_given_out_on_the_card(allocator));

    let picture = HostVulkanTexture::new(
        &device,
        &TextureDescriptor::new(256, 256, TextureFormat::Rgba8Unorm)
            .with_usage(TextureUsages::TEXTURE_BINDING),
    )
    .expect("a texture");
    let with_a_picture = allocator.card_memory_by_use();
    assert!(with_a_picture.pictures >= before.pictures + 256 * 256 * 4);
    assert_eq!(with_a_picture.meshes, before.meshes);

    let mesh = HostVulkanBuffer::new_geometry_for(
        &device,
        4096,
        BufferUsages::VERTEX | BufferUsages::COPY_DST,
    )
    .expect("a geometry buffer");
    let with_a_mesh = allocator.card_memory_by_use();
    assert!(with_a_mesh.meshes >= before.meshes + 4096);
    assert_eq!(with_a_mesh.pictures, with_a_picture.pictures);
    assert_eq!(in_all(with_a_mesh), bytes_given_out_on_the_card(allocator));

    // A made-up handle, noted and forgotten without the device: no memory is behind it.
    let memory = vk::DeviceMemory::from_raw(u64::MAX);
    allocator.note_the_memory_of_a_picture(memory, 512);
    assert_eq!(
        allocator.card_memory_by_use().pictures,
        with_a_mesh.pictures + 512
    );
    allocator.forget_the_memory_of_a_picture(memory);

    drop((picture, mesh));
    assert_eq!(allocator.card_memory_by_use(), before);
    assert_eq!(in_all(before), bytes_given_out_on_the_card(allocator));
}

#[test]
fn a_buffer_is_for_what_its_usage_says_first_of_all_a_structure_then_a_mesh() {
    use vk::BufferUsageFlags as Usage;
    let address = Usage::SHADER_DEVICE_ADDRESS;
    for (usage, is_for) in [
        (
            Usage::ACCELERATION_STRUCTURE_STORAGE_KHR | address,
            UseOfCardMemory::RayTracingStructure,
        ),
        (
            Usage::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR | address,
            UseOfCardMemory::Mesh,
        ),
        (
            Usage::INDEX_BUFFER | Usage::STORAGE_BUFFER,
            UseOfCardMemory::Mesh,
        ),
        (
            Usage::STORAGE_BUFFER | address,
            UseOfCardMemory::OtherBuffer,
        ),
    ] {
        assert_eq!(UseOfCardMemory::of_a_buffer(usage), is_for, "{usage:?}");
    }
}
