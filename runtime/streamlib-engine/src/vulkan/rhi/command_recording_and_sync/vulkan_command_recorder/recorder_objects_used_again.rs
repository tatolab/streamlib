// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The command pool, command buffer and fence a recorder records and submits with, kept on the
//! device once a recorder is done with them and used by the next: making a set takes a driver
//! longer than a small recording and its submission do.

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::{Error, Result};

/// How many sets a device keeps that no recorder uses. A frame has a few recorders at once; a burst
/// of more gives its memory back.
const MOST_KEPT: usize = 32;

/// What one recorder records and submits with.
pub(super) struct RecorderObjects {
    /// The queue family the pool's command buffer is submitted to.
    pub(super) queue_family_index: u32,
    pub(super) command_pool: vk::CommandPool,
    pub(super) command_buffer: vk::CommandBuffer,
    /// Unsignaled, and no submission's, as a recorder is handed it.
    pub(super) completion_fence: vk::Fence,
}

impl RecorderObjects {
    /// A new set for the recorder `label`.
    fn made(device: &vulkanalia::Device, label: &str, queue_family_index: u32) -> Result<Self> {
        let pool_info = vk::CommandPoolCreateInfo::builder()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
            .queue_family_index(queue_family_index)
            .build();
        let command_pool =
            unsafe { device.create_command_pool(&pool_info, None) }.map_err(|e| {
                Error::GpuError(format!(
                    "RhiCommandRecorder '{label}': vkCreateCommandPool failed: {e}"
                ))
            })?;

        let alloc_info = vk::CommandBufferAllocateInfo::builder()
            .command_pool(command_pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1)
            .build();
        let buffers = match unsafe { device.allocate_command_buffers(&alloc_info) } {
            Ok(b) => b,
            Err(e) => {
                unsafe { device.destroy_command_pool(command_pool, None) };
                return Err(Error::GpuError(format!(
                    "RhiCommandRecorder '{label}': vkAllocateCommandBuffers failed: {e}"
                )));
            }
        };

        // Starts unsignaled — first `begin()` sees no submission in
        // flight and skips the fence wait.
        let fence_info = vk::FenceCreateInfo::builder()
            .flags(vk::FenceCreateFlags::empty())
            .build();
        let completion_fence = match unsafe { device.create_fence(&fence_info, None) } {
            Ok(f) => f,
            Err(e) => {
                unsafe {
                    device.destroy_command_pool(command_pool, None);
                }
                return Err(Error::GpuError(format!(
                    "RhiCommandRecorder '{label}': vkCreateFence failed: {e}"
                )));
            }
        };
        Ok(Self {
            queue_family_index,
            command_pool,
            command_buffer: buffers[0],
            completion_fence,
        })
    }

    /// Destroys the set, whose submissions have all completed.
    fn destroy(self, device: &vulkanalia::Device) {
        unsafe {
            device.destroy_fence(self.completion_fence, None);
            device.destroy_command_pool(self.command_pool, None);
        }
    }
}

/// The sets a device keeps that no recorder uses, each with its command buffer not pending and its
/// fence unsignaled.
#[derive(Default)]
pub(crate) struct RecorderObjectsUsedAgain(Mutex<Vec<RecorderObjects>>);

impl RecorderObjectsUsedAgain {
    /// A kept set for the queue family, or a new one where none is kept.
    pub(super) fn take(
        &self,
        device: &vulkanalia::Device,
        label: &str,
        queue_family_index: u32,
    ) -> Result<RecorderObjects> {
        let kept = {
            let mut kept = self.0.lock();
            (kept.iter())
                .rposition(|objects| objects.queue_family_index == queue_family_index)
                .map(|index| kept.swap_remove(index))
        };
        match kept {
            Some(objects) => Ok(objects),
            None => RecorderObjects::made(device, label, queue_family_index),
        }
    }

    /// Keeps the set of a recorder let go of. `is_done_with` is whether every submission of it is
    /// known to have completed and its fence is unsignaled: else it is destroyed, as is one past
    /// [`MOST_KEPT`].
    pub(super) fn give_back(
        &self,
        device: &vulkanalia::Device,
        objects: RecorderObjects,
        is_done_with: bool,
    ) {
        let mut kept = self.0.lock();
        if is_done_with && kept.len() < MOST_KEPT {
            kept.push(objects);
            return;
        }
        drop(kept);
        objects.destroy(device);
    }

    /// Destroys every set kept, as the device's own teardown does once its queues are idle.
    pub(crate) fn destroy_every_one(&self, device: &vulkanalia::Device) {
        for objects in std::mem::take(&mut *self.0.lock()) {
            objects.destroy(device);
        }
    }

    /// How many sets are kept.
    #[cfg(test)]
    pub(super) fn kept(&self) -> usize {
        self.0.lock().len()
    }
}
