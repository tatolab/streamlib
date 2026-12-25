// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An encode session torn down while the GPU still holds frames, held by the
//! process's reaper of stalled teardowns until the GPU is done with them.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use streamlib_consumer_rhi::{ConsumerVulkanBuffer, OwnedVulkanVideoCodecDevice};
use streamlib_surface_client::SurfaceShareConnection;
use streamlib_vulkan_video::{RgbaPixelBufferVideoEncoder, TeardownTheGpuOutlasted, VideoResult};

use crate::texture_imported_onto_the_encode_device::TexturesImportedOntoTheEncodeDevice;
use crate::video_frames_on_the_gpu::VideoFramesOnTheGpu;

/// The longest each answer of the surface-share service is waited for. Every
/// other stalled teardown waits behind this one, and it asks once or twice for
/// each surface held, so a service that hangs holds them up for longer.
const LONGEST_SURFACE_SHARE_IS_WAITED_FOR: Duration = Duration::from_secs(2);

/// Everything the session held. Its fields drop in order: the encoder before
/// the imports its frames read, and the connection, whose closing lets go of
/// whatever is still checked out on it, after both.
pub(crate) struct EncodeSessionTheGpuOutlasted {
    pub(crate) node_type_name: &'static str,
    pub(crate) encoder: RgbaPixelBufferVideoEncoder,
    pub(crate) frames_on_the_gpu: VideoFramesOnTheGpu,
    pub(crate) _imported_pixel_buffers: HashMap<String, Arc<ConsumerVulkanBuffer>>,
    pub(crate) _imported_textures: TexturesImportedOntoTheEncodeDevice,
    pub(crate) surface_share_connection: Arc<SurfaceShareConnection>,
    pub(crate) _device: Arc<OwnedVulkanVideoCodecDevice>,
}

impl TeardownTheGpuOutlasted for EncodeSessionTheGpuOutlasted {
    fn the_gpu_is_done(&self) -> VideoResult<bool> {
        self.encoder.the_gpu_is_done_with_everything_by_now()
    }

    /// Each surface's layout is published before its check-out is let go of,
    /// so its producer never takes a slot back in a layout nobody told it of.
    unsafe fn let_go_of_everything(mut self: Box<Self>) {
        let node_type_name = self.node_type_name;
        for bounded in [
            self.surface_share_connection
                .set_read_timeout(Some(LONGEST_SURFACE_SHARE_IS_WAITED_FOR)),
            self.surface_share_connection
                .set_write_timeout(Some(LONGEST_SURFACE_SHARE_IS_WAITED_FOR)),
        ] {
            if let Err(unbounded) = bounded {
                tracing::warn!(
                    "{node_type_name}: the surface-share service is waited for without a bound: \
                     {unbounded}"
                );
            }
        }
        // Every frame was reported not encoded as the session tore down, so
        // none is read back here: the encoder lets go of what each one read.
        let _ = self.encoder.encoder_mut().take_the_finished_encodes();
        self.encoder
            .let_go_of_the_pixel_buffer_once_its_copy_landed();
        self.frames_on_the_gpu
            .let_go_of_every_surface_the_gpu_is_done_with(
                node_type_name,
                &self.surface_share_connection,
            );
        let (_, not_encoded) = self.frames_on_the_gpu.take_what_was_read_back();
        for why in not_encoded {
            tracing::warn!("{why}");
        }
    }
}
