// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long the GPU's own video encoder or decoder took over each picture, by the times its queue
//! writes before and after. A driver whose video queue writes no times has none, and nothing else
//! changes.

use std::sync::Arc;
use std::time::Duration;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::{QueryPoolDescriptor, VulkanQueryPool, VulkanVideoCodecDevice};

#[cfg(test)]
pub(crate) mod tests;

/// The times a video queue writes around the pictures under way on it, each in a place of its own.
pub(crate) struct TimesOnAVideoQueue {
    written: Option<TimesTheQueueWrites>,
}

struct TimesTheQueueWrites {
    vulkan_device: Arc<dyn VulkanVideoCodecDevice>,
    /// Two queries for each place: as its picture begins, and once it is done.
    query_pool: VulkanQueryPool,
    clock: ClockOfAQueue,
}

impl TimesOnAVideoQueue {
    /// Room for the times of `places` pictures at once on the queues of `queue_family_index`.
    pub(crate) fn on_the_queue_family(
        vulkan_device: &Arc<dyn VulkanVideoCodecDevice>,
        queue_family_index: u32,
        places: u32,
    ) -> Self {
        let Some(clock) = ClockOfAQueue::of(vulkan_device.as_ref(), queue_family_index) else {
            tracing::info!(queue_family_index, "this GPU's video queue writes no times");
            return Self { written: None };
        };
        let query_pool = VulkanQueryPool::new(
            vulkan_device,
            &QueryPoolDescriptor {
                label: "times_on_a_video_queue",
                query_type: vk::QueryType::TIMESTAMP,
                query_count: places * 2,
                pipeline_statistics: vk::QueryPipelineStatisticFlags::empty(),
                video_encode_feedback_flags: vk::VideoEncodeFeedbackFlagsKHR::empty(),
                video_profile: None,
            },
        )
        .inspect_err(|refusal| tracing::warn!("pictures are coded without their times: {refusal}"));
        Self {
            written: query_pool.ok().map(|query_pool| TimesTheQueueWrites {
                vulkan_device: Arc::clone(vulkan_device),
                query_pool,
                clock,
            }),
        }
    }

    /// Record that the picture in `place` begins here.
    ///
    /// # Safety
    /// `command_buffer` is recording on the queue family, outside a video coding scope, and the
    /// GPU is done with the last picture in `place`.
    pub(crate) unsafe fn record_a_picture_begins(
        &self,
        command_buffer: vk::CommandBuffer,
        place: u32,
    ) {
        let Some(written) = &self.written else {
            return;
        };
        let device = written.vulkan_device.device();
        let query_pool = written.query_pool.handle();
        // SAFETY: the caller's contract; the place's two queries are the pool's.
        unsafe {
            device.cmd_reset_query_pool(command_buffer, query_pool, place * 2, 2);
            device.cmd_write_timestamp2(
                command_buffer,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                query_pool,
                place * 2,
            );
        }
    }

    /// Record that the picture in `place` is done here.
    ///
    /// # Safety
    /// `command_buffer` is the one [`Self::record_a_picture_begins`] recorded the picture in.
    pub(crate) unsafe fn record_a_picture_is_done(
        &self,
        command_buffer: vk::CommandBuffer,
        place: u32,
    ) {
        if let Some(written) = &self.written {
            // SAFETY: the caller's contract; the query was reset as the picture began.
            unsafe {
                written.vulkan_device.device().cmd_write_timestamp2(
                    command_buffer,
                    vk::PipelineStageFlags2::ALL_COMMANDS,
                    written.query_pool.handle(),
                    place * 2 + 1,
                );
            }
        }
    }

    /// How long the picture in `place` took, once the GPU is done with it; `None` where the queue
    /// wrote no times.
    pub(crate) fn how_long_a_picture_took(&self, place: u32) -> Option<Duration> {
        let written = self.written.as_ref()?;
        match written.query_pool.fetch_two_timestamps(place * 2) {
            Ok(began_and_done) => Some(written.clock.between(began_and_done)),
            Err(unread) => {
                tracing::debug!("the time of a picture was not read: {unread}");
                None
            }
        }
    }
}

/// What the counts a queue writes as its times mean.
#[derive(Debug, Clone, Copy)]
struct ClockOfAQueue {
    /// How many low bits of a count hold; the others are zero.
    valid_bits: u32,
    nanoseconds_a_count: f64,
}

impl ClockOfAQueue {
    /// `None` for a queue family that writes no times.
    fn of(vulkan_device: &dyn VulkanVideoCodecDevice, queue_family_index: u32) -> Option<Self> {
        let physical_device = vulkan_device.physical_device();
        // SAFETY: the physical device is the instance's, which outlives the borrow.
        let (families, properties) = unsafe {
            let instance = vulkan_device.instance();
            (
                instance.get_physical_device_queue_family_properties(physical_device),
                instance.get_physical_device_properties(physical_device),
            )
        };
        let valid_bits = families
            .get(queue_family_index as usize)?
            .timestamp_valid_bits;
        (valid_bits > 0).then_some(Self {
            valid_bits,
            nanoseconds_a_count: f64::from(properties.limits.timestamp_period),
        })
    }

    /// The time from `began` to `done`, over a count that starts again from zero between them.
    fn between(self, [began, done]: [u64; 2]) -> Duration {
        let counts = done.wrapping_sub(began) & (u64::MAX >> (64 - self.valid_bits.clamp(1, 64)));
        Duration::from_nanos((counts as f64 * self.nanoseconds_a_count).round() as u64)
    }
}
