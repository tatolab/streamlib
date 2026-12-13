// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Producer pool slots' textures imported onto the encode device, each with
//! the `produce_done` timeline its registration carried, and the one way the
//! encoder reaches a frame's texture: once the GPU has done the write the
//! frame names.

use std::collections::HashMap;

use streamlib_consumer_rhi::{ConsumerVulkanTexture, ConsumerVulkanTimelineSemaphore};
use streamlib_surface_client::pool_slot_key_of_surface_id;

use crate::video_encode_on_a_device::VideoFrameToEncode;

/// A pool slot's texture on the encode device and its `produce_done`
/// timeline, imported once and read by every frame over the slot.
pub struct TextureImportedOntoTheEncodeDevice {
    pub texture: ConsumerVulkanTexture,
    pub produce_done: Option<ConsumerVulkanTimelineSemaphore>,
}

/// The textures imported onto the encode device, by producer pool slot.
#[derive(Default)]
pub struct TexturesImportedOntoTheEncodeDevice {
    by_pool_slot: HashMap<String, TextureImportedOntoTheEncodeDevice>,
}

impl TexturesImportedOntoTheEncodeDevice {
    /// Whether the pool slot `surface_id` names is imported.
    pub fn holds(&self, surface_id: &str) -> bool {
        self.by_pool_slot
            .contains_key(pool_slot_key_of_surface_id(surface_id))
    }

    /// How many pool slots are imported.
    pub fn count(&self) -> usize {
        self.by_pool_slot.len()
    }

    /// Let go of every import.
    pub fn let_go_of_every_one(&mut self) {
        self.by_pool_slot.clear();
    }

    /// Keep `imported` as the import of the pool slot `surface_id` names.
    pub fn keep(&mut self, surface_id: &str, imported: TextureImportedOntoTheEncodeDevice) {
        self.by_pool_slot
            .insert(pool_slot_key_of_surface_id(surface_id).to_owned(), imported);
    }

    /// The texture `frame`'s pixels are in, once the GPU has done the write
    /// the frame names, as [`wait_for_the_write_a_frame_names`] waits: nothing
    /// reads the texture before.
    pub fn texture_once_its_write_is_done(
        &self,
        node_type_name: &str,
        frame: &VideoFrameToEncode,
    ) -> Result<&ConsumerVulkanTexture, String> {
        let imported = self
            .by_pool_slot
            .get(pool_slot_key_of_surface_id(&frame.surface_id))
            .ok_or_else(|| {
                format!(
                    "{node_type_name}: surface {:?} was not imported",
                    frame.surface_id
                )
            })?;
        wait_for_the_write_a_frame_names(imported.produce_done.as_ref(), node_type_name, frame)?;
        Ok(&imported.texture)
    }
}

/// Wait on the encode device, as
/// [`streamlib_consumer_rhi::wait_for_the_producers_write`] waits, for
/// `produce_done` to reach the value `frame` names: the GPU has finished the
/// write the encoder is about to read.
pub fn wait_for_the_write_a_frame_names(
    produce_done: Option<&ConsumerVulkanTimelineSemaphore>,
    node_type_name: &str,
    frame: &VideoFrameToEncode,
) -> Result<(), String> {
    streamlib_consumer_rhi::wait_for_the_producers_write(produce_done, frame.produce_done_value)
        .map_err(|unwaited| format!("{node_type_name}: frame {:?}: {unwaited}", frame.surface_id))
}
