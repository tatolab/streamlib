// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::Ordering;

use parking_lot::{Mutex, MutexGuard};
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{ComputeBindingKind, DESCRIPTOR_SET_OF_THE_RAY_COUNT};
use crate::core::{Error, Result};

use super::pipeline_counting_rays::PipelineRecordedThrough;
use super::{
    BindingResource, ComputeDispatchSlot, PassCountingItsRays, PendingState,
    VulkanComputeKernelInner,
};

impl VulkanComputeKernelInner {
    /// Run the kernel: write all staged descriptors, record bind+push+dispatch,
    /// submit to the device queue, and wait on its dispatch slot's fence before
    /// returning.
    ///
    /// Every binding declared at construction must have been set since the last
    /// dispatch (unset bindings are an error — Vulkan's behavior in that case
    /// is undefined, so we refuse to dispatch).
    pub(crate) fn dispatch(
        &self,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    ) -> Result<()> {
        // Drained up-front so set_* calls during the dispatch go to the next.
        let staged = self.drain_pending();
        self.dispatch_staged(staged, group_count_x, group_count_y, group_count_z)
    }

    /// [`Self::dispatch`] with bindings staged apart from the kernel's own,
    /// as one [`super::ComputeKernelDispatch`] stages them.
    pub(super) fn dispatch_staged(
        &self,
        pending: PendingState,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    ) -> Result<()> {
        self.refuse_bindings_left_unset(&pending)?;

        // Held until this dispatch's fence signals, so no other dispatch
        // touches the slot's command buffer or descriptor set meanwhile.
        let slot = self.take_a_dispatch_slot();
        unsafe {
            self.device
                .reset_fences(&[slot.fence])
                .map_err(|e| Error::GpuError(format!("Failed to reset compute fence: {e}")))?;

            self.device
                .reset_command_buffer(slot.command_buffer, vk::CommandBufferResetFlags::empty())
                .map_err(|e| Error::GpuError(format!("Failed to reset command buffer: {e}")))?;

            let begin_info = vk::CommandBufferBeginInfo::builder()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)
                .build();
            self.device
                .begin_command_buffer(slot.command_buffer, &begin_info)
                .map_err(|e| Error::GpuError(format!("Failed to begin command buffer: {e}")))?;
        }

        self.record_inner(
            slot.command_buffer,
            slot.descriptor_set,
            &pending,
            None,
            group_count_x,
            group_count_y,
            group_count_z,
        )?;

        unsafe {
            self.device
                .end_command_buffer(slot.command_buffer)
                .map_err(|e| Error::GpuError(format!("Failed to end command buffer: {e}")))?;

            let cmd_info = vk::CommandBufferSubmitInfo::builder()
                .command_buffer(slot.command_buffer)
                .build();
            let cmd_infos = [cmd_info];
            let submit = vk::SubmitInfo2::builder()
                .command_buffer_infos(&cmd_infos)
                .build();

            let this_submission = self.vulkan_device.submit_to_queue_as(
                &self.label,
                self.queue,
                &[submit],
                slot.fence,
            )?;
            self.submissions_using_it
                .note_a_submission_using_it(&this_submission);
        }

        self.vulkan_device.wait_for_fences_blocking_counted(
            &[slot.fence],
            format_args!("Compute kernel '{}' awaiting its dispatch", self.label),
        )
    }

    /// A dispatch slot no other dispatch holds, waiting for one when every
    /// slot is in flight. A free slot's fence is signaled, because a dispatch
    /// keeps its slot until its own fence signals; only a failed wait, which
    /// means the device is lost, releases a slot whose work may still run.
    fn take_a_dispatch_slot(&self) -> MutexGuard<'_, ComputeDispatchSlot> {
        let slot_count = self.dispatch_slots.len();
        let first = self.next_dispatch_slot.fetch_add(1, Ordering::Relaxed) % slot_count;
        self.dispatch_slots
            .iter()
            .cycle()
            .skip(first)
            .take(slot_count)
            .find_map(Mutex::try_lock)
            .unwrap_or_else(|| self.dispatch_slots[first].lock())
    }

    /// Record bind + push-constants + dispatch into a caller-owned
    /// command buffer (already in the `Recording` state via
    /// `vkBeginCommandBuffer`). Does **not** submit or wait; the caller
    /// is responsible for surrounding `end`/`submit`/sync.
    ///
    /// Drains the kernel's pending `set_*` state on entry, same as
    /// [`Self::dispatch`]. Validates every declared binding has been
    /// set; mismatches surface as [`Error::GpuError`] before any GPU
    /// recording happens.
    ///
    /// **Caller contract:** no other `record` on this kernel may be in
    /// flight — every `record` writes the one descriptor set kept for it,
    /// and Vulkan disallows updating an in-use descriptor set. A
    /// [`super::ComputeKernelDispatch`] uses its own slot's set and its own
    /// staging, so it may run alongside; a plain `set_*` then `dispatch`
    /// shares this staging with `record`, so it may not. For
    /// per-frame use, the recorder's own timeline-semaphore wait between
    /// frames satisfies this.
    pub(crate) fn record(
        &self,
        command_buffer: vk::CommandBuffer,
        counting_its_rays: Option<PassCountingItsRays>,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    ) -> Result<()> {
        let pending = self.drain_pending();
        self.refuse_bindings_left_unset(&pending)?;
        self.record_inner(
            command_buffer,
            self.record_descriptor_set,
            &pending,
            counting_its_rays,
            group_count_x,
            group_count_y,
            group_count_z,
        )
    }

    /// [`Self::record`] with bindings staged apart from the kernel's own, into
    /// batch descriptor set `batch_descriptor_set`.
    pub(super) fn record_staged_into_batch_descriptor_set(
        &self,
        command_buffer: vk::CommandBuffer,
        batch_descriptor_set: usize,
        staged: &PendingState,
        counting_its_rays: Option<PassCountingItsRays>,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    ) -> Result<()> {
        let descriptor_set = *self
            .batch_descriptor_sets
            .get(batch_descriptor_set)
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "Compute kernel '{}': batch descriptor set {batch_descriptor_set} is past \
                     the {} it holds",
                    self.label,
                    self.batch_descriptor_sets.len()
                ))
            })?;
        self.refuse_bindings_left_unset(staged)?;
        self.record_inner(
            command_buffer,
            descriptor_set,
            staged,
            counting_its_rays,
            group_count_x,
            group_count_y,
            group_count_z,
        )
    }

    fn drain_pending(&self) -> PendingState {
        std::mem::take(&mut *self.pending.lock())
    }

    fn refuse_bindings_left_unset(&self, pending: &PendingState) -> Result<()> {
        for spec in &self.bindings {
            if !pending.bindings.contains_key(&spec.binding) {
                return Err(Error::GpuError(format!(
                    "Compute kernel '{}': binding {} ({:?}) not set before dispatch",
                    self.label, spec.binding, spec.kind
                )));
            }
        }
        if self.push_constant_size > 0 && pending.push_constants.is_empty() {
            return Err(Error::GpuError(format!(
                "Compute kernel '{}': push constants not set before dispatch",
                self.label
            )));
        }
        Ok(())
    }

    fn record_inner(
        &self,
        command_buffer: vk::CommandBuffer,
        descriptor_set: vk::DescriptorSet,
        pending: &PendingState,
        counting_its_rays: Option<PassCountingItsRays>,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    ) -> Result<()> {
        self.flush_descriptor_writes(descriptor_set, pending)?;
        let PipelineRecordedThrough {
            pipeline,
            pipeline_layout,
        } = counting_its_rays.map_or(
            PipelineRecordedThrough {
                pipeline: self.shared_pipeline.pipeline,
                pipeline_layout: self.shared_pipeline.pipeline_layout,
            },
            |counting| counting.through,
        );

        unsafe {
            self.device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                pipeline,
            );

            self.device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                pipeline_layout,
                0,
                &[descriptor_set],
                &[],
            );
            if let Some(counting) = counting_its_rays {
                self.device.cmd_bind_descriptor_sets(
                    command_buffer,
                    vk::PipelineBindPoint::COMPUTE,
                    pipeline_layout,
                    DESCRIPTOR_SET_OF_THE_RAY_COUNT,
                    &[counting.descriptor_set],
                    &[counting.byte_offset_of_the_count],
                );
            }

            if self.push_constant_size > 0 {
                self.device.cmd_push_constants(
                    command_buffer,
                    pipeline_layout,
                    vk::ShaderStageFlags::COMPUTE,
                    0,
                    &pending.push_constants,
                );
            }

            self.device
                .cmd_dispatch(command_buffer, group_count_x, group_count_y, group_count_z);
        }

        Ok(())
    }

    fn flush_descriptor_writes(
        &self,
        descriptor_set: vk::DescriptorSet,
        pending: &PendingState,
    ) -> Result<()> {
        let mut buffer_infos: Vec<vk::DescriptorBufferInfo> =
            Vec::with_capacity(self.bindings.len());
        let mut image_infos: Vec<vk::DescriptorImageInfo> = Vec::with_capacity(self.bindings.len());
        let mut writes: Vec<vk::WriteDescriptorSet> = Vec::with_capacity(self.bindings.len());
        let mut acceleration_structures: Vec<vk::AccelerationStructureKHR> = Vec::new();

        // Build the *_info vectors first so all slot pointers are stable, then
        // build writes that reference them by index.
        struct Slot {
            binding: u32,
            ty: vk::DescriptorType,
            buffer_idx: Option<usize>,
            image_idx: Option<usize>,
            acceleration_structure_idx: Option<usize>,
        }
        let mut slots: Vec<Slot> = Vec::with_capacity(self.bindings.len());

        for spec in &self.bindings {
            let res = pending.bindings.get(&spec.binding).expect("checked above");
            match (spec.kind, res) {
                (
                    ComputeBindingKind::StorageBuffer,
                    BindingResource::Buffer {
                        buffer,
                        offset,
                        range,
                    },
                ) => {
                    let idx = buffer_infos.len();
                    buffer_infos.push(
                        vk::DescriptorBufferInfo::builder()
                            .buffer(*buffer)
                            .offset(*offset)
                            .range(*range)
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::STORAGE_BUFFER,
                        buffer_idx: Some(idx),
                        image_idx: None,
                        acceleration_structure_idx: None,
                    });
                }
                (
                    ComputeBindingKind::UniformBuffer,
                    BindingResource::Buffer {
                        buffer,
                        offset,
                        range,
                    },
                ) => {
                    let idx = buffer_infos.len();
                    buffer_infos.push(
                        vk::DescriptorBufferInfo::builder()
                            .buffer(*buffer)
                            .offset(*offset)
                            .range(*range)
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::UNIFORM_BUFFER,
                        buffer_idx: Some(idx),
                        image_idx: None,
                        acceleration_structure_idx: None,
                    });
                }
                (
                    ComputeBindingKind::SampledTexture,
                    BindingResource::SampledImage { view, sampler },
                ) => {
                    let idx = image_infos.len();
                    image_infos.push(
                        vk::DescriptorImageInfo::builder()
                            .sampler(*sampler)
                            .image_view(*view)
                            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                        buffer_idx: None,
                        image_idx: Some(idx),
                        acceleration_structure_idx: None,
                    });
                }
                (
                    ComputeBindingKind::SampledImage,
                    BindingResource::SampledImageOnly { view, layout },
                ) => {
                    let idx = image_infos.len();
                    image_infos.push(
                        vk::DescriptorImageInfo::builder()
                            .image_view(*view)
                            .image_layout(layout.as_vk())
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::SAMPLED_IMAGE,
                        buffer_idx: None,
                        image_idx: Some(idx),
                        acceleration_structure_idx: None,
                    });
                }
                (ComputeBindingKind::StorageImage, BindingResource::StorageImage { view }) => {
                    let idx = image_infos.len();
                    image_infos.push(
                        vk::DescriptorImageInfo::builder()
                            .image_view(*view)
                            .image_layout(vk::ImageLayout::GENERAL)
                            .build(),
                    );
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::STORAGE_IMAGE,
                        buffer_idx: None,
                        image_idx: Some(idx),
                        acceleration_structure_idx: None,
                    });
                }
                (
                    ComputeBindingKind::AccelerationStructure,
                    BindingResource::AccelerationStructure { handle },
                ) => {
                    let idx = acceleration_structures.len();
                    acceleration_structures.push(*handle);
                    slots.push(Slot {
                        binding: spec.binding,
                        ty: vk::DescriptorType::ACCELERATION_STRUCTURE_KHR,
                        buffer_idx: None,
                        image_idx: None,
                        acceleration_structure_idx: Some(idx),
                    });
                }
                _ => {
                    return Err(Error::GpuError(format!(
                        "Compute kernel '{}': binding {} kind/resource mismatch (declared {:?})",
                        self.label, spec.binding, spec.kind
                    )));
                }
            }
        }

        // The structure a write names travels in a struct chained to it, which
        // is kept in place here until the writes are made.
        let mut acceleration_structure_writes: Vec<vk::WriteDescriptorSetAccelerationStructureKHR> =
            acceleration_structures
                .iter()
                .map(|handle| {
                    vk::WriteDescriptorSetAccelerationStructureKHR::builder()
                        .acceleration_structures(std::slice::from_ref(handle))
                        .build()
                })
                .collect();

        for slot in &slots {
            let mut write = vk::WriteDescriptorSet::builder()
                .dst_set(descriptor_set)
                .dst_binding(slot.binding)
                .descriptor_type(slot.ty);
            if let Some(i) = slot.buffer_idx {
                write = write.buffer_info(std::slice::from_ref(&buffer_infos[i]));
            }
            if let Some(i) = slot.image_idx {
                write = write.image_info(std::slice::from_ref(&image_infos[i]));
            }
            let mut write = write.build();
            if let Some(i) = slot.acceleration_structure_idx {
                // `descriptor_count` comes from the buffer or image slice, and
                // this write has neither.
                write.descriptor_count = 1;
                write.next = std::ptr::from_mut(&mut acceleration_structure_writes[i]).cast();
            }
            writes.push(write);
        }

        unsafe {
            self.device
                .update_descriptor_sets(&writes, &[] as &[vk::CopyDescriptorSet]);
        }
        Ok(())
    }
}
