// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The H.265 coding tools a session turns on, each only where the driver says it writes it.

use vulkanalia::vk;

/// The optional H.265 coding tools of one session's parameter sets and slice headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct H265CodingTools {
    /// `sps_temporal_mvp_enabled_flag`, and each P picture's `slice_temporal_mvp_enabled_flag`.
    pub(crate) temporal_motion_vector_prediction: bool,
    /// `sign_data_hiding_enabled_flag`.
    pub(crate) sign_data_hiding: bool,
    /// `entropy_coding_sync_enabled_flag`: each row of coding tree blocks can be decoded beside
    /// the one above it.
    pub(crate) wavefront_parallel_processing: bool,
}

impl H265CodingTools {
    /// Every tool `std_syntax_flags`, a driver's `VkVideoEncodeH265CapabilitiesKHR` answer,
    /// says it can write.
    pub(crate) fn the_driver_writes(std_syntax_flags: vk::VideoEncodeH265StdFlagsKHR) -> Self {
        use vk::VideoEncodeH265StdFlagsKHR as Std;
        Self {
            temporal_motion_vector_prediction: std_syntax_flags
                .contains(Std::SPS_TEMPORAL_MVP_ENABLED_FLAG_SET),
            sign_data_hiding: std_syntax_flags.contains(Std::SIGN_DATA_HIDING_ENABLED_FLAG_SET),
            wavefront_parallel_processing: std_syntax_flags
                .contains(Std::ENTROPY_CODING_SYNC_ENABLED_FLAG_SET),
        }
    }
}
