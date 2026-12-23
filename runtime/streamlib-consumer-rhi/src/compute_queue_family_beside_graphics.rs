// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The family compute runs on beside the graphics queue. The engine and every
//! process importing its images choose it alike from the device both are on:
//! an image exported as OPAQUE_FD is imported by an image of the same creation
//! parameters, the families it is shared between among them.

use vulkanalia::vk;

/// The second family compute runs on beside the graphics queue: one without
/// graphics, else another that does it all, as every family of MoltenVK does;
/// `None` on a device with no such family. A family that codes video is never
/// chosen.
pub fn compute_queue_family_beside_graphics(
    queue_families: &[vk::QueueFamilyProperties],
    graphics_queue_family_index: u32,
) -> Option<u32> {
    let index_of_the_first_that_runs_compute = |accepts: &dyn Fn(u32, vk::QueueFlags) -> bool| {
        queue_families
            .iter()
            .zip(0u32..)
            .find(|(family, index)| {
                family.queue_flags.contains(vk::QueueFlags::COMPUTE)
                    && !family.queue_flags.intersects(
                        vk::QueueFlags::VIDEO_DECODE_KHR | vk::QueueFlags::VIDEO_ENCODE_KHR,
                    )
                    && accepts(*index, family.queue_flags)
            })
            .map(|(_, index)| index)
    };
    index_of_the_first_that_runs_compute(&|_, flags| !flags.contains(vk::QueueFlags::GRAPHICS))
        .or_else(|| {
            index_of_the_first_that_runs_compute(&|index, _| index != graphics_queue_family_index)
        })
}

/// The families an image both queues use is shared between; none where no
/// compute queue runs beside the graphics one, and one family owns it.
pub fn queue_families_sharing_an_image(
    graphics_queue_family_index: u32,
    compute_queue_family_index: Option<u32>,
) -> Vec<u32> {
    compute_queue_family_index
        .map(|compute| vec![graphics_queue_family_index, compute])
        .unwrap_or_default()
}
