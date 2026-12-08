// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Filling a registered texture's mip chain on a helper's behalf.

use crate::core::context::{GpuContext, TextureRegistration};
use crate::core::error::{Error, Result};
use streamlib_consumer_rhi::VulkanLayout;

impl GpuContext {
    /// Fill every mip level of the texture `surface_id` names below level 0
    /// from level 0, answering once the fill has retired with the
    /// registration and the layout it settled in.
    ///
    /// Every level rests in `SHADER_READ_ONLY_OPTIMAL` after the fill, ready
    /// for a kernel to sample, or in `GENERAL` when the texture cannot be
    /// sampled. Refuses a retired frame, a texture of one level, and one
    /// nothing has written, which holds no level 0 to fill from; the
    /// recorder refuses what it cannot blit.
    pub(crate) fn fill_mip_chain_of_surface(
        &self,
        surface_id: &str,
    ) -> Result<(String, TextureRegistration)> {
        self.refuse_a_retired_frame_id(surface_id)?;
        let registration =
            self.resolve_texture_registration_by_surface_id(surface_id, None, 0, 0)?;
        let texture = registration.texture();
        if texture.mip_level_count() < 2 {
            return Err(Error::GpuError(format!(
                "surface {surface_id} has one mip level, so it has no chain to fill; acquire it \
                 with a mip_level_count above 1"
            )));
        }
        let layout_now = registration.current_layout();
        if layout_now == VulkanLayout::UNDEFINED {
            return Err(Error::GpuError(format!(
                "surface {surface_id} has never been written, so its level 0 holds nothing to \
                 fill the chain from"
            )));
        }
        let layout_at_rest = if texture.supports_sampled_read() {
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL
        } else {
            VulkanLayout::GENERAL
        };

        let mut mip_chain_fill_recorder_slot = self.mip_chain_fill_recorder.lock();
        let recorder = match mip_chain_fill_recorder_slot.as_mut() {
            Some(recorder) => recorder,
            None => {
                mip_chain_fill_recorder_slot.insert(self.create_command_recorder("mip_chain_fill")?)
            }
        };
        recorder.begin()?;
        if let Err(record_failure) =
            recorder.record_mip_chain_from_its_first_level(texture, layout_now, layout_at_rest)
        {
            recorder.abort_recording();
            return Err(record_failure);
        }
        recorder.submit()?;
        // Between the submit and the wait: once the queue holds the recording
        // the transitions belong to the GPU, and a failed wait must not leave
        // the tracked layout describing a state it has left.
        registration.update_layout(layout_at_rest);
        recorder.wait_for_completion()?;
        drop(mip_chain_fill_recorder_slot);

        Ok((surface_id.to_string(), registration))
    }
}

impl crate::core::context::GpuContextLimitedAccess {
    /// See [`GpuContext::fill_mip_chain_of_surface`].
    pub(crate) fn fill_mip_chain_of_surface(
        &self,
        surface_id: &str,
    ) -> Result<(String, TextureRegistration)> {
        self.host_inner().fill_mip_chain_of_surface(surface_id)
    }
}
