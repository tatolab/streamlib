// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Producer pool slots' textures imported onto the encode device, each with
//! the `produce_done` timeline its registration carried, which the encode of
//! a frame over the slot waits on, on the GPU, for the write the frame names.

use std::collections::HashMap;
use std::sync::Arc;

use streamlib_consumer_rhi::{ConsumerVulkanTexture, ConsumerVulkanTimelineSemaphore};
use streamlib_surface_client::pool_slot_key_of_surface_id;

use crate::video_encode_on_a_device::VideoFrameToEncode;

/// A pool slot's texture on the encode device and its `produce_done`
/// timeline, imported once and read by every frame over the slot, each of
/// which shares them until the GPU is done with it.
pub struct TextureImportedOntoTheEncodeDevice {
    pub texture: Arc<ConsumerVulkanTexture>,
    pub produce_done: Option<Arc<ConsumerVulkanTimelineSemaphore>>,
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

    /// Let go of every import; a frame on the GPU keeps the one it reads.
    pub fn let_go_of_every_one(&mut self) {
        self.by_pool_slot.clear();
    }

    /// Keep `imported` as the import of the pool slot `surface_id` names.
    pub fn keep(&mut self, surface_id: &str, imported: TextureImportedOntoTheEncodeDevice) {
        self.by_pool_slot
            .insert(pool_slot_key_of_surface_id(surface_id).to_owned(), imported);
    }

    /// The import `frame`'s pixels are in, with the timeline its write
    /// signals; nothing reads the texture before the GPU waits for that write.
    pub fn imported_for(
        &self,
        node_type_name: &str,
        frame: &VideoFrameToEncode,
    ) -> Result<&TextureImportedOntoTheEncodeDevice, String> {
        self.by_pool_slot
            .get(pool_slot_key_of_surface_id(&frame.surface_id))
            .ok_or_else(|| {
                format!(
                    "{node_type_name}: surface {:?} was not imported",
                    frame.surface_id
                )
            })
    }
}
