// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The rate control a session is opened with: the shape each use asks for, held to what the
//! driver takes.

use vulkanalia::vk;
use vulkanalia::vk::HasBuilder as _;

use crate::vk_video_encoder::vk_video_gop_structure::VkVideoGopStructure;

use super::config::{EncoderUse, RateControlMode};

/// A rate control mode with its bitrates and the leaky bucket they are held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RateControlShape {
    pub(crate) mode: RateControlMode,
    /// Bits per second; 0 in a mode that takes no bitrate.
    pub(crate) average_bitrate: u32,
    /// Bits per second; the average's equal in CBR, as the Vulkan spec requires.
    pub(crate) max_bitrate: u32,
    pub(crate) virtual_buffer_ms: u32,
    pub(crate) initial_virtual_buffer_ms: u32,
}

impl RateControlShape {
    /// A shape that carries no bitrate, for a constant QP or the driver's own default.
    pub(crate) const fn without_a_bitrate(mode: RateControlMode) -> Self {
        Self {
            mode,
            average_bitrate: 0,
            max_bitrate: 0,
            virtual_buffer_ms: 0,
            initial_virtual_buffer_ms: 0,
        }
    }

    /// How `encoder_use` spends `bitrate_bps`. Live pictures are held to the rate over a short
    /// buffer, so no picture takes much longer than another to cross the network; a recording
    /// spends up to twice the rate where the picture needs it.
    ///
    /// On an RTX 3090 at 1080p60, a link of the stream's own bitrate falls at most 166 ms behind
    /// a live stream. A 100 ms buffer makes that 76 ms, but the worst picture loses 0.5 dB; a
    /// buffer of one frame, 27 ms, and the worst picture loses 1.5 dB.
    pub(crate) fn aimed_at(
        bitrate_bps: u32,
        encoder_use: EncoderUse,
        frames_per_second: u32,
    ) -> Self {
        let one_frame_ms = 1_000_u32.div_ceil(frames_per_second.max(1));
        let (mode, max_bitrate, virtual_buffer_ms) = match encoder_use {
            EncoderUse::LiveStream => (RateControlMode::Cbr, bitrate_bps, 250.max(one_frame_ms)),
            EncoderUse::LowestLatency => (RateControlMode::Cbr, bitrate_bps, one_frame_ms),
            EncoderUse::Recording => (RateControlMode::Vbr, bitrate_bps.saturating_mul(2), 1_000),
        };
        Self {
            mode,
            average_bitrate: bitrate_bps,
            max_bitrate,
            virtual_buffer_ms,
            initial_virtual_buffer_ms: virtual_buffer_ms / 2,
        }
    }

    /// Whether the mode codes to a bitrate, and so carries a rate control layer.
    pub(crate) fn has_a_bitrate(&self) -> bool {
        matches!(self.mode, RateControlMode::Cbr | RateControlMode::Vbr)
    }

    /// This shape with its bitrates inside `max_bitrate` and its mode among
    /// `rate_control_modes`, as the driver reports both: the other bitrate mode stands in for
    /// one it lacks, and a constant QP for both.
    pub(crate) fn held_to_what_the_driver_takes(
        self,
        rate_control_modes: vk::VideoEncodeRateControlModeFlagsKHR,
        driver_max_bitrate: u64,
    ) -> Self {
        if !self.has_a_bitrate() {
            return self;
        }
        let takes = |mode: RateControlMode| rate_control_modes.contains(mode.to_vk_flags());
        if driver_max_bitrate == 0 || !(takes(RateControlMode::Cbr) || takes(RateControlMode::Vbr))
        {
            tracing::warn!(
                asked_for = ?self,
                "the GPU's encoder codes to no bitrate; encoding at a constant QP"
            );
            return Self::without_a_bitrate(RateControlMode::Cqp);
        }
        let highest_bitrate = u32::try_from(driver_max_bitrate).unwrap_or(u32::MAX);
        let average_bitrate = self.average_bitrate.min(highest_bitrate);
        let max_bitrate = self.max_bitrate.min(highest_bitrate);
        let other_mode = match self.mode {
            RateControlMode::Cbr => RateControlMode::Vbr,
            _ => RateControlMode::Cbr,
        };
        let mode = if !takes(self.mode) && takes(other_mode) {
            other_mode
        } else {
            self.mode
        };
        let held = Self {
            mode,
            average_bitrate,
            max_bitrate: if mode == RateControlMode::Cbr {
                average_bitrate
            } else {
                max_bitrate
            },
            ..self
        };
        if average_bitrate < self.average_bitrate || mode != self.mode {
            tracing::warn!(
                asked_for = ?self,
                encoding_with = ?held,
                driver_max_bitrate,
                "the GPU's encoder does not take the rate control asked for"
            );
        }
        held
    }
}

/// The group of pictures `gop` codes, as the H.265 rate controller plans its bits over it: each
/// P picture predicts from the one before it.
pub(crate) fn h265_rate_control_of_the_gop(
    gop: &VkVideoGopStructure,
) -> vk::VideoEncodeH265RateControlInfoKHR {
    let mut flags = vk::VideoEncodeH265RateControlFlagsKHR::empty();
    if gop.gop_frame_count() > 0 {
        flags |= vk::VideoEncodeH265RateControlFlagsKHR::REGULAR_GOP
            | vk::VideoEncodeH265RateControlFlagsKHR::REFERENCE_PATTERN_FLAT;
    }
    *vk::VideoEncodeH265RateControlInfoKHR::builder()
        .flags(flags)
        .gop_frame_count(gop.gop_frame_count())
        .idr_period(gop.idr_period())
        .consecutive_b_frame_count(u32::from(gop.consecutive_b_frame_count()))
        .sub_layer_count(1)
}
