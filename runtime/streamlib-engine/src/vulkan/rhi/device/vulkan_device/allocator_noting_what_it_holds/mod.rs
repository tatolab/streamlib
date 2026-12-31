// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The device's memory allocator, noting what each buffer and image it holds is for, so that a
//! recording can say what the graphics card's memory went to.

use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard};

use vulkanalia::VkResult;
use vulkanalia::vk;
use vulkanalia_vma as vma;

/// How many bytes of the card's own memory the buffers and images the runtime made take, by what
/// they are for. Together they are all of it; what another program made and shares is not in it, and
/// neither is the processor's memory that the card reads in place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CardMemoryByUse {
    /// Every image: textures, targets and frames.
    pub(crate) pictures: u64,
    /// Buffers of vertices, of indices, and of what ray tracing structures are built from.
    pub(crate) meshes: u64,
    /// The structures rays are traced through.
    pub(crate) ray_tracing_structures: u64,
    pub(crate) other_buffers: u64,
}

/// What a buffer or an image is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UseOfCardMemory {
    Picture,
    Mesh,
    RayTracingStructure,
    OtherBuffer,
}

impl UseOfCardMemory {
    fn of_a_buffer(usage: vk::BufferUsageFlags) -> Self {
        if usage.contains(vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR) {
            Self::RayTracingStructure
        } else if usage.intersects(
            vk::BufferUsageFlags::VERTEX_BUFFER
                | vk::BufferUsageFlags::INDEX_BUFFER
                | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
        ) {
            Self::Mesh
        } else {
            Self::OtherBuffer
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum HeldOnTheCard {
    Buffer(vk::Buffer),
    Image(vk::Image),
    /// The memory of a picture made of what the system's own graphics allocated for it.
    MemoryOfAPicture(vk::DeviceMemory),
}

/// The allocator, through which every buffer and image it holds is made and destroyed.
pub(crate) struct AllocatorNotingWhatItHolds {
    allocator: Arc<vma::Allocator>,
    /// What each buffer and image in the card's own memory is for, and its bytes there.
    held_on_the_card: Mutex<HashMap<HeldOnTheCard, (UseOfCardMemory, u64)>>,
}

impl Deref for AllocatorNotingWhatItHolds {
    type Target = Arc<vma::Allocator>;

    fn deref(&self) -> &Self::Target {
        &self.allocator
    }
}

impl AllocatorNotingWhatItHolds {
    pub(super) fn over(allocator: Arc<vma::Allocator>) -> Self {
        Self {
            allocator,
            held_on_the_card: Mutex::default(),
        }
    }

    fn held(&self) -> MutexGuard<'_, HashMap<HeldOnTheCard, (UseOfCardMemory, u64)>> {
        self.held_on_the_card
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn note(&self, made: HeldOnTheCard, is_for: UseOfCardMemory, allocation: vma::Allocation) {
        let info = self.allocator.get_allocation_info(allocation);
        let memory = self.allocator.get_memory_properties();
        let heap = memory.memory_types[info.memoryType as usize].heap_index;
        if memory.memory_heaps[heap as usize]
            .flags
            .contains(vk::MemoryHeapFlags::DEVICE_LOCAL)
        {
            self.held().insert(made, (is_for, info.size));
        }
    }

    /// `vmaCreateBuffer` from the allocator's own memory.
    ///
    /// # Safety
    /// As [`vma::Alloc::create_buffer`].
    pub(crate) unsafe fn create_buffer(
        &self,
        buffer_info: impl vk::Cast<Target = vk::BufferCreateInfo>,
        options: &vma::AllocationOptions,
    ) -> VkResult<(vk::Buffer, vma::Allocation)> {
        // SAFETY: the caller answers for what is asked.
        unsafe { self.create_buffer_from(&*self.allocator, buffer_info, options) }
    }

    /// `vmaCreateBuffer` from `memory`, the allocator's own or a pool of its.
    ///
    /// # Safety
    /// As [`vma::Alloc::create_buffer`].
    pub(super) unsafe fn create_buffer_from(
        &self,
        memory: &impl vma::Alloc,
        buffer_info: impl vk::Cast<Target = vk::BufferCreateInfo>,
        options: &vma::AllocationOptions,
    ) -> VkResult<(vk::Buffer, vma::Allocation)> {
        let is_for = UseOfCardMemory::of_a_buffer(buffer_info.as_ref().usage);
        // SAFETY: the caller answers for what is asked.
        let (buffer, allocation) = unsafe { memory.create_buffer(buffer_info, options) }?;
        self.note(HeldOnTheCard::Buffer(buffer), is_for, allocation);
        Ok((buffer, allocation))
    }

    /// `vmaCreateImage` from the allocator's own memory.
    ///
    /// # Safety
    /// As [`vma::Alloc::create_image`].
    pub(crate) unsafe fn create_image(
        &self,
        image_info: impl vk::Cast<Target = vk::ImageCreateInfo>,
        options: &vma::AllocationOptions,
    ) -> VkResult<(vk::Image, vma::Allocation)> {
        // SAFETY: the caller answers for what is asked.
        unsafe { self.create_image_from(&*self.allocator, image_info, options) }
    }

    /// `vmaCreateImage` from `memory`, the allocator's own or a pool of its.
    ///
    /// # Safety
    /// As [`vma::Alloc::create_image`].
    pub(super) unsafe fn create_image_from(
        &self,
        memory: &impl vma::Alloc,
        image_info: impl vk::Cast<Target = vk::ImageCreateInfo>,
        options: &vma::AllocationOptions,
    ) -> VkResult<(vk::Image, vma::Allocation)> {
        // SAFETY: the caller answers for what is asked.
        let (image, allocation) = unsafe { memory.create_image(image_info, options) }?;
        self.note(
            HeldOnTheCard::Image(image),
            UseOfCardMemory::Picture,
            allocation,
        );
        Ok((image, allocation))
    }

    /// `vmaDestroyBuffer`.
    ///
    /// # Safety
    /// As [`vma::Allocator::destroy_buffer`].
    pub(crate) unsafe fn destroy_buffer(&self, buffer: vk::Buffer, allocation: vma::Allocation) {
        // Before it is destroyed: another may be made of the same handle at once.
        self.held().remove(&HeldOnTheCard::Buffer(buffer));
        // SAFETY: the caller answers for both.
        unsafe { self.allocator.destroy_buffer(buffer, allocation) };
    }

    /// `vmaDestroyImage`.
    ///
    /// # Safety
    /// As [`vma::Allocator::destroy_image`].
    pub(crate) unsafe fn destroy_image(&self, image: vk::Image, allocation: vma::Allocation) {
        // Before it is destroyed: another may be made of the same handle at once.
        self.held().remove(&HeldOnTheCard::Image(image));
        // SAFETY: the caller answers for both.
        unsafe { self.allocator.destroy_image(image, allocation) };
    }

    /// Note `bytes` of `memory`, which the runtime had the system's own graphics allocate for a
    /// picture, until [`Self::forget_the_memory_of_a_picture`].
    #[cfg(any(target_os = "macos", target_os = "windows", test))]
    pub(crate) fn note_the_memory_of_a_picture(&self, memory: vk::DeviceMemory, bytes: u64) {
        self.held().insert(
            HeldOnTheCard::MemoryOfAPicture(memory),
            (UseOfCardMemory::Picture, bytes),
        );
    }

    /// Called before `memory` is freed, noted or not.
    pub(super) fn forget_the_memory_of_a_picture(&self, memory: vk::DeviceMemory) {
        self.held().remove(&HeldOnTheCard::MemoryOfAPicture(memory));
    }

    /// What the card's memory held for now is for.
    pub(crate) fn card_memory_by_use(&self) -> CardMemoryByUse {
        let mut by_use = CardMemoryByUse::default();
        for &(is_for, bytes) in self.held().values() {
            *match is_for {
                UseOfCardMemory::Picture => &mut by_use.pictures,
                UseOfCardMemory::Mesh => &mut by_use.meshes,
                UseOfCardMemory::RayTracingStructure => &mut by_use.ray_tracing_structures,
                UseOfCardMemory::OtherBuffer => &mut by_use.other_buffers,
            } += bytes;
        }
        by_use
    }
}

#[cfg(test)]
mod tests;
