// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The shared memory a tab's painted frames reach its node in: a fixed count
//! of slots, each one frame of packed BGRA at the tab's extent. The host
//! writes a slot only while the node does not hold it.

use crate::shared_memory_of_the_frame_slots::{MappedSharedMemory, SharedMemoryHandedOver};

/// Bytes one painted pixel takes in a slot.
pub const FRAME_SLOT_BYTES_PER_PIXEL: u64 = 4;

/// Bytes one slot takes for a frame of `width × height`.
pub fn frame_slot_byte_size(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height) * FRAME_SLOT_BYTES_PER_PIXEL
}

/// A tab's frame slots, mapped into this process.
pub struct BrowserHostTabFrameSlots {
    shared_memory: MappedSharedMemory,
    slot_byte_size: usize,
    slot_count: u32,
}

impl BrowserHostTabFrameSlots {
    /// Create `slot_count` slots of `width × height`, mapped for writing.
    pub fn create(slot_count: u32, width: u32, height: u32) -> std::io::Result<Self> {
        let slot_byte_size = addressable_slot_byte_size(width, height)?;
        let byte_size_of_every_slot = byte_size_of_every_slot(slot_byte_size, slot_count)?;
        if byte_size_of_every_slot == 0 {
            return Err(std::io::Error::other(
                "a tab needs at least one frame slot of 1x1",
            ));
        }
        Ok(Self {
            shared_memory: MappedSharedMemory::create(byte_size_of_every_slot)?,
            slot_byte_size,
            slot_count,
        })
    }

    /// Map the slots the host handed over as `shared_memory`, for reading.
    pub fn map_handed_over(
        shared_memory: SharedMemoryHandedOver,
        slot_count: u32,
        width: u32,
        height: u32,
    ) -> std::io::Result<Self> {
        let slot_byte_size = addressable_slot_byte_size(width, height)?;
        let byte_size_of_every_slot = byte_size_of_every_slot(slot_byte_size, slot_count)?;
        let shared_memory = MappedSharedMemory::map_handed_over(shared_memory)?;
        if shared_memory.byte_size() < byte_size_of_every_slot {
            return Err(std::io::Error::other(format!(
                "the host handed {} bytes of frame slots, short of the {byte_size_of_every_slot} \
                 {slot_count} slots of {width}x{height} take",
                shared_memory.byte_size()
            )));
        }
        Ok(Self {
            shared_memory,
            slot_byte_size,
            slot_count,
        })
    }

    /// The descriptor the node maps these slots from.
    #[cfg(unix)]
    pub fn shared_memory_descriptor(&self) -> std::os::fd::RawFd {
        self.shared_memory.descriptor()
    }

    /// The name the node maps these slots by, which no other process guesses.
    #[cfg(windows)]
    pub fn shared_memory_name(&self) -> &str {
        self.shared_memory.name()
    }

    pub fn slot_count(&self) -> u32 {
        self.slot_count
    }

    /// Slot `slot`'s bytes, for the side that holds it.
    ///
    /// # Safety
    ///
    /// The other process does not write `slot` while the returned slice lives.
    pub unsafe fn slot(&self, slot: u32) -> Option<&[u8]> {
        (slot < self.slot_count).then(|| {
            // SAFETY: `slot` is inside the mapping, which lives as long as `self`.
            unsafe {
                std::slice::from_raw_parts(
                    self.shared_memory
                        .mapped_base()
                        .add(slot as usize * self.slot_byte_size),
                    self.slot_byte_size,
                )
            }
        })
    }

    /// Slot `slot`'s bytes for writing, on the side that created the slots.
    ///
    /// # Safety
    ///
    /// The node does not hold `slot`, and nothing else in this process
    /// touches it while the returned slice lives.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn slot_for_writing(&self, slot: u32) -> Option<&mut [u8]> {
        (slot < self.slot_count).then(|| {
            // SAFETY: the caller's contract; the mapping is writable on the
            // creating side.
            unsafe {
                std::slice::from_raw_parts_mut(
                    self.shared_memory
                        .mapped_base()
                        .add(slot as usize * self.slot_byte_size),
                    self.slot_byte_size,
                )
            }
        })
    }
}

fn addressable_slot_byte_size(width: u32, height: u32) -> std::io::Result<usize> {
    usize::try_from(frame_slot_byte_size(width, height))
        .map_err(|_| std::io::Error::other("a frame slot is past this machine's address space"))
}

fn byte_size_of_every_slot(slot_byte_size: usize, slot_count: u32) -> std::io::Result<usize> {
    slot_byte_size
        .checked_mul(slot_count as usize)
        .ok_or_else(|| {
            std::io::Error::other("the frame slots are past this machine's address space")
        })
}

#[cfg(test)]
mod tests;
