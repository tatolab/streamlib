// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The rate control a session is opened with: the shape each use asks for, held to what the
//! driver takes.

use vulkanalia::vk;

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

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY_MODE: vk::VideoEncodeRateControlModeFlagsKHR =
        vk::VideoEncodeRateControlModeFlagsKHR::from_bits_truncate(
            vk::VideoEncodeRateControlModeFlagsKHR::DISABLED.bits()
                | vk::VideoEncodeRateControlModeFlagsKHR::CBR.bits()
                | vk::VideoEncodeRateControlModeFlagsKHR::VBR.bits(),
        );
    const RTX_3090_MAX_BITRATE: u64 = 120_000_000;

    #[test]
    fn a_live_stream_never_asks_for_more_than_its_bitrate() {
        for encoder_use in [EncoderUse::LiveStream, EncoderUse::LowestLatency] {
            let shape = RateControlShape::aimed_at(6_000_000, encoder_use, 60);
            assert_eq!(shape.average_bitrate, 6_000_000);
            assert_eq!(shape.max_bitrate, 6_000_000, "{encoder_use:?}");
            assert_eq!(shape.mode, RateControlMode::Cbr, "{encoder_use:?}");
        }
    }

    #[test]
    fn a_recording_may_spend_twice_its_bitrate_without_overflowing() {
        let shape = RateControlShape::aimed_at(6_000_000, EncoderUse::Recording, 60);
        assert_eq!(shape.mode, RateControlMode::Vbr);
        assert_eq!(shape.max_bitrate, 12_000_000);
        let largest = RateControlShape::aimed_at(u32::MAX, EncoderUse::Recording, 60);
        assert_eq!(largest.max_bitrate, u32::MAX);
    }

    #[test]
    fn every_use_fills_its_buffer_within_its_size() {
        for encoder_use in [
            EncoderUse::LiveStream,
            EncoderUse::LowestLatency,
            EncoderUse::Recording,
        ] {
            let shape = RateControlShape::aimed_at(1_000_000, encoder_use, 60);
            assert!(shape.virtual_buffer_ms > 0, "{encoder_use:?}");
            assert!(shape.initial_virtual_buffer_ms <= shape.virtual_buffer_ms);
        }
    }

    #[test]
    fn bitrates_are_held_to_the_drivers_highest() {
        let held = RateControlShape::aimed_at(100_000_000, EncoderUse::Recording, 60)
            .held_to_what_the_driver_takes(EVERY_MODE, RTX_3090_MAX_BITRATE);
        assert_eq!(held.average_bitrate, 100_000_000);
        assert_eq!(held.max_bitrate, 120_000_000);
        let held = RateControlShape::aimed_at(200_000_000, EncoderUse::LiveStream, 60)
            .held_to_what_the_driver_takes(EVERY_MODE, RTX_3090_MAX_BITRATE);
        assert_eq!(
            (held.average_bitrate, held.max_bitrate),
            (120_000_000, 120_000_000)
        );
    }

    #[test]
    fn a_bitrate_mode_the_driver_lacks_gives_way_to_the_one_it_has() {
        let only_cbr = vk::VideoEncodeRateControlModeFlagsKHR::CBR;
        let held = RateControlShape::aimed_at(6_000_000, EncoderUse::Recording, 60)
            .held_to_what_the_driver_takes(only_cbr, RTX_3090_MAX_BITRATE);
        assert_eq!(held.mode, RateControlMode::Cbr);
        assert_eq!(held.max_bitrate, held.average_bitrate);
        let only_vbr = vk::VideoEncodeRateControlModeFlagsKHR::VBR;
        let held = RateControlShape::aimed_at(6_000_000, EncoderUse::LiveStream, 60)
            .held_to_what_the_driver_takes(only_vbr, RTX_3090_MAX_BITRATE);
        assert_eq!(held.mode, RateControlMode::Vbr);
        assert_eq!(held.max_bitrate, 6_000_000);
    }

    #[test]
    fn a_constant_qp_is_left_as_it_is() {
        let constant_qp = RateControlShape::without_a_bitrate(RateControlMode::Cqp);
        assert_eq!(
            constant_qp
                .held_to_what_the_driver_takes(vk::VideoEncodeRateControlModeFlagsKHR::empty(), 0),
            constant_qp
        );
    }

    #[test]
    fn a_driver_that_codes_to_no_bitrate_encodes_at_a_constant_qp() {
        let asked_for = RateControlShape::aimed_at(6_000_000, EncoderUse::LiveStream, 60);
        let constant_qp = RateControlShape::without_a_bitrate(RateControlMode::Cqp);
        for (rate_control_modes, driver_max_bitrate) in [
            (
                vk::VideoEncodeRateControlModeFlagsKHR::DISABLED,
                RTX_3090_MAX_BITRATE,
            ),
            (
                vk::VideoEncodeRateControlModeFlagsKHR::empty(),
                RTX_3090_MAX_BITRATE,
            ),
            (EVERY_MODE, 0),
        ] {
            assert_eq!(
                asked_for.held_to_what_the_driver_takes(rate_control_modes, driver_max_bitrate),
                constant_qp
            );
        }
    }

    #[test]
    fn the_lowest_latency_buffers_one_frame() {
        for (frames_per_second, buffer_ms) in [(60, 17), (30, 34)] {
            let shape =
                RateControlShape::aimed_at(6_000_000, EncoderUse::LowestLatency, frames_per_second);
            assert_eq!(shape.virtual_buffer_ms, buffer_ms);
        }
    }
}
