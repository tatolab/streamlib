// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a helper's exchange client answers on Windows, where no frame reaches a helper yet.

use std::convert::Infallible;

use streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody;

use super::HelperProcessGpuExchangeClient;

impl HelperProcessGpuExchangeClient {
    /// Refuse a pooled frame a message brings: nothing carries its memory to this process.
    pub(crate) fn note_and_claim_the_pooled_gpu_frame_a_read_carries_refusing_by_message(
        &self,
        _pooled_frame: GpuPoolSlotFrameDescriptorBody,
    ) -> Result<Option<Infallible>, String> {
        Err("reading a GPU frame another process shares is not supported on Windows yet".to_owned())
    }

    /// Note nothing: every frame a message could bring is refused first.
    pub(crate) fn note_the_engine_writes_a_brought_frame(&self, _surface_id: &str) {}
}
