// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::core::rhi::Texture;
use crate::core::{Error, Result};

use super::SurfaceStoreInner;

impl SurfaceStoreInner {
    pub(super) fn lookup_texture(
        &self,
        surface_id: &str,
    ) -> Result<(Texture, streamlib_consumer_rhi::VulkanLayout)> {
        Err(Error::NotSupported(format!(
            "lookup_texture of '{surface_id}': on Windows the engine reads only textures it made \
             itself"
        )))
    }
}
