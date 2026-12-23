// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn family_of(queue_flags: vk::QueueFlags) -> vk::QueueFamilyProperties {
    vk::QueueFamilyProperties {
        queue_flags,
        queue_count: 1,
        ..Default::default()
    }
}

#[test]
fn the_engine_device_requests_no_video_queue_family() {
    let queue_families_of_a_discrete_gpu_with_video_engines = [
        family_of(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER),
        family_of(vk::QueueFlags::TRANSFER),
        family_of(vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER),
        family_of(vk::QueueFlags::TRANSFER | vk::QueueFlags::VIDEO_DECODE_KHR),
        family_of(vk::QueueFlags::TRANSFER | vk::QueueFlags::VIDEO_ENCODE_KHR),
    ];

    let selection = super::HostVulkanQueueFamilySelection::from_queue_families(
        &queue_families_of_a_discrete_gpu_with_video_engines,
    )
    .expect("a graphics family is present");

    assert_eq!(selection.distinct_queue_family_indices(), vec![0, 1, 2]);
    for family_index in selection.distinct_queue_family_indices() {
        assert!(
            !queue_families_of_a_discrete_gpu_with_video_engines[family_index as usize]
                .queue_flags
                .intersects(vk::QueueFlags::VIDEO_DECODE_KHR | vk::QueueFlags::VIDEO_ENCODE_KHR),
            "family {family_index} is a video family"
        );
    }
}

#[test]
fn a_device_whose_only_transfer_only_family_codes_video_transfers_on_graphics() {
    let selection = super::HostVulkanQueueFamilySelection::from_queue_families(&[
        family_of(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER),
        family_of(vk::QueueFlags::TRANSFER | vk::QueueFlags::VIDEO_DECODE_KHR),
    ])
    .expect("a graphics family is present");

    assert_eq!(selection.distinct_queue_family_indices(), vec![0]);
}

/// MoltenVK names four families alike, each doing it all with one queue.
#[test]
fn compute_runs_on_the_second_family_where_every_one_does_it_all() {
    let does_it_all =
        family_of(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER);
    let selection = super::HostVulkanQueueFamilySelection::from_queue_families(&[does_it_all; 4])
        .expect("a graphics family is present");

    assert_eq!(selection.compute_queue_family_index, Some(1));
    assert_eq!(selection.distinct_queue_family_indices(), vec![0, 1]);
}

#[test]
fn a_family_without_graphics_is_chosen_for_compute_over_one_that_does_it_all() {
    let does_it_all =
        family_of(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER);
    let selection = super::HostVulkanQueueFamilySelection::from_queue_families(&[
        does_it_all,
        does_it_all,
        family_of(vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER),
    ])
    .expect("a graphics family is present");

    assert_eq!(selection.compute_queue_family_index, Some(2));
}

#[test]
fn a_device_of_one_family_runs_compute_on_the_graphics_queue() {
    let selection = super::HostVulkanQueueFamilySelection::from_queue_families(&[family_of(
        vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER,
    )])
    .expect("a graphics family is present");

    assert_eq!(selection.compute_queue_family_index, None);
}
